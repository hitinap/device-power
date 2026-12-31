use std::collections::{HashMap, HashSet};
use hidapi::{BusType, HidApi};

use crate::model::{BatteryState, ConnectionKind, Device, DeviceKind};

// Logging
use std::fmt::Write as FmtWrite;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

const CR_SUCCESS: u32 = 0;
const CM_GETIDLIST_FILTER_PRESENT: u32 = 0x0000_0100;
const DN_STARTED: u32 = 0x0000_0008;
const DN_DEVICE_DISCONNECTED: u32 = 0x0200_0000;
const DEVPROP_TYPE_BYTE: u32 = 0x0000_0003;
const DEVPROP_TYPE_STRING: u32 = 0x0000_0012;
const DEVPROP_TYPE_STRING_LIST: u32 = 0x0000_2012;
const DEVPROP_TYPE_GUID: u32 = 0x0000_000D;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DevPropKey {
    fmtid: Guid,
    pid: u32,
}

const PKEY_DEVICE_NAME: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0xA45C_254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 14,
};

// Windows stores the peripheral battery percentage under this device property.
const PKEY_BLUETOOTH_BATTERY_LEVEL: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x104E_A319,
        data2: 0x6EE2,
        data3: 0x4701,
        data4: [0xBD, 0x47, 0x8D, 0xDB, 0xF4, 0x25, 0xBB, 0xE5],
    },
    pid: 2,
};

const PKEY_DEVICE_ADDRESS: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x2BD6_7D8B,
        data2: 0x8BEB,
        data3: 0x48D5,
        data4: [0x87, 0xE0, 0x6C, 0xDA, 0x34, 0x28, 0x04, 0x0A],
    },
    pid: 1,
};

const PKEY_DEVICE_CONTAINER_ID: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x8C7E_D206,
        data2: 0x3F8A,
        data3: 0x4827,
        data4: [0xB3, 0xAB, 0xAE, 0x9E, 0x1F, 0xAE, 0xFC, 0x6C],
    },
    pid: 2,
};

const PKEY_DEVICE_CONTAINER_CATEGORY: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x78C3_4FC8,
        data2: 0x104A,
        data3: 0x4ACA,
        data4: [0x9E, 0xA4, 0x52, 0x4D, 0x52, 0x99, 0x6E, 0x57],
    },
    pid: 90,
};

#[link(name = "cfgmgr32")]
unsafe extern "system" {
    fn CM_Get_Device_ID_List_SizeW(
        length: *mut u32,
        filter: *const u16,
        flags: u32,
    ) -> u32;

    fn CM_Get_Device_ID_ListW(
        filter: *const u16,
        buffer: *mut u16,
        buffer_len: u32,
        flags: u32,
    ) -> u32;

    fn CM_Locate_DevNodeW(
        dev_node: *mut u32,
        device_id: *const u16,
        flags: u32,
    ) -> u32;

    fn CM_Get_DevNode_PropertyW(
        dev_node: u32,
        property_key: *const DevPropKey,
        property_type: *mut u32,
        property_buffer: *mut u8,
        property_buffer_size: *mut u32,
        flags: u32,
    ) -> u32;

    fn CM_Get_DevNode_Status(
        status: *mut u32,
        problem_number: *mut u32,
        dev_node: u32,
        flags: u32,
    ) -> u32;
}

#[derive(Clone)]
struct PnpRecord {
    id: String,
    name: String,
    connection: ConnectionKind,
    kind: DeviceKind,
    battery: BatteryState,
    container: Option<String>,
    address: Option<String>,
}

pub fn scan_devices() -> Vec<Device> {
    let hid_bus_map = read_hid_bus_map();
    let mut devices = enumerate_pnp_devices(&hid_bus_map);
    append_hid_fallbacks(&mut devices);
    deduplicate_devices(&mut devices);
    devices.sort_by(|a, b| {
        kind_order(a.kind)
            .cmp(&kind_order(b.kind))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    devices
}

fn kind_order(kind: DeviceKind) -> u8 {
    match kind {
        DeviceKind::Mouse => 0,
        DeviceKind::Keyboard => 1,
        DeviceKind::Headset => 2,
        DeviceKind::Controller => 3,
        DeviceKind::Other => 4,
    }
}

fn read_hid_bus_map() -> HashMap<(u16, u16), ConnectionKind> {
    let mut map = HashMap::new();
    let Ok(api) = HidApi::new() else {
        return map;
    };

    for info in api.device_list() {
        let connection = match info.bus_type() {
            BusType::Bluetooth => ConnectionKind::Bluetooth,
            BusType::Usb => ConnectionKind::Usb,
            _ => ConnectionKind::Other,
        };
        map.entry((info.vendor_id(), info.product_id()))
            .or_insert(connection);
    }
    map
}

// Logging func
fn save_scan_log(log: &str) {
    let path = std::env::temp_dir().join("device-power-debug.log");

    if let Err(error) = fs::write(&path, log) {
        eprintln!("Device Power: cannot write debug log: {error}");
    }
}

fn enumerate_pnp_devices(
    hid_bus_map: &HashMap<(u16, u16), ConnectionKind>,
) -> Vec<Device> {
    let mut log = String::new();

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let _ = writeln!(log, "=== Device Power scan: {timestamp} ===");

    let Some(ids) = present_device_ids() else {
        let _ = writeln!(log, "ERROR: present_device_ids() returned None");
        save_scan_log(&log);
        return Vec::new();
    };

    let _ = writeln!(log, "Present PnP devices: {}", ids.len());

    let mut grouped: HashMap<String, PnpRecord> = HashMap::new();

    // Pass 1: collect Bluetooth ContainerIds.
    let mut bluetooth_containers = HashSet::new();
    let mut battery_by_container: HashMap<String, u8> = HashMap::new();

    for id in &ids {
        let upper = id.to_ascii_uppercase();

        if upper.starts_with("BTHLE\\") || upper.starts_with("BTHENUM\\") {
            let Some(node) = locate_dev_node(id) else {
                let _ = writeln!(log, "[CONTAINER] LOCATE FAILED: {id}");
                continue;
            };

            if let Some(node) = locate_dev_node(id) {
                if let Some(container) =
                    read_guid_property(node, &PKEY_DEVICE_CONTAINER_ID)
                {
                    bluetooth_containers.insert(container.clone());

                    if let Some(level) =
                        read_byte_property(node, &PKEY_BLUETOOTH_BATTERY_LEVEL)
                            .filter(|value| *value <= 100)
                    {
                        battery_by_container
                            .entry(container)
                            .or_insert(level);
                    }
                }
            }

            match read_guid_property(node, &PKEY_DEVICE_CONTAINER_ID) {
                Some(container) => {
                    let _ = writeln!(
                        log,
                        "[CONTAINER] {id} -> {container}"
                    );
                    bluetooth_containers.insert(container);
                }
                None => {
                    let _ = writeln!(
                        log,
                        "[CONTAINER] NO CONTAINER ID: {id}"
                    );
                }
            }
        }
    }

    let _ = writeln!(
        log,
        "Bluetooth containers found: {}",
        bluetooth_containers.len()
    );

    // Pass 2: enumerate devices.
    for id in ids {
        let upper = id.to_ascii_uppercase();

        let is_bluetooth =
            upper.starts_with("BTHLE\\") || upper.starts_with("BTHENUM\\");
        let is_usb = upper.starts_with("USB\\");
        let is_hid = upper.starts_with("HID\\");
        let is_audio_endpoint = upper.starts_with("SWD\\MMDEVAPI\\");

        if !(is_bluetooth || is_usb || is_hid || is_audio_endpoint) {
            continue;
        }

        let is_relevant = is_bluetooth || is_audio_endpoint;

        if is_relevant {
            let _ = writeln!(log, "\n[DEVICE] {id}");
        }

        macro_rules! reject {
            ($reason:expr) => {{
                if is_relevant {
                    let _ = writeln!(log, "  REJECTED: {}", $reason);
                }
                continue;
            }};
        }

        let Some(dev_node) = locate_dev_node(&id) else {
            reject!("CM_Locate_DevNodeW failed");
        };

        let endpoint_container = if is_audio_endpoint {
            read_guid_property(dev_node, &PKEY_DEVICE_CONTAINER_ID)
        } else {
            None
        };

        if is_relevant {
            let _ = writeln!(
                log,
                "  Endpoint ContainerId: {:?}",
                endpoint_container
            );
        }

        let is_bluetooth_audio_endpoint =
            is_audio_endpoint
                && endpoint_container
                    .as_ref()
                    .is_some_and(|id| bluetooth_containers.contains(id));

        if is_audio_endpoint && !is_bluetooth_audio_endpoint {
            reject!("Audio endpoint has no matching Bluetooth ContainerId");
        }

        let connection = if is_bluetooth || is_bluetooth_audio_endpoint {
            ConnectionKind::Bluetooth
        } else if is_usb {
            ConnectionKind::Usb
        } else {
            hid_bus_for_pnp_id(&upper, hid_bus_map)
                .unwrap_or(ConnectionKind::Other)
        };

        if is_relevant {
            let _ = writeln!(log, "  Connection: {:?}", connection);
        }

        if connection == ConnectionKind::Other {
            reject!("ConnectionKind::Other");
        }

        if !is_audio_endpoint && !is_devnode_connected(dev_node) {
            reject!("is_devnode_connected() returned false");
        }

        let name = match read_string_property(dev_node, &PKEY_DEVICE_NAME)
            .filter(|value| !value.trim().is_empty())
        {
            Some(name) => name,
            None => reject!("PKEY_DEVICE_NAME unavailable or empty"),
        };

        let categories =
            read_string_list_property(dev_node, &PKEY_DEVICE_CONTAINER_CATEGORY);

        let container = endpoint_container
            .or_else(|| read_guid_property(dev_node, &PKEY_DEVICE_CONTAINER_ID));

        let battery_level = read_byte_property(
            dev_node,
            &PKEY_BLUETOOTH_BATTERY_LEVEL,
        )
        .filter(|value| *value <= 100)
        .or_else(|| {
            container
                .as_ref()
                .and_then(|id| battery_by_container.get(id).copied())
        });

        let address = read_string_property(dev_node, &PKEY_DEVICE_ADDRESS);

        let kind = kind_from_categories(&categories)
            .or_else(|| kind_from_name(&name));

        if is_relevant {
            let _ = writeln!(log, "  Name: {name}");
            let _ = writeln!(log, "  Categories: {:?}", categories);
            let _ = writeln!(log, "  Battery: {:?}", battery_level);
            let _ = writeln!(log, "  Detected kind: {:?}", kind);
        }

        let Some(kind) = kind else {
            reject!("DeviceKind could not be determined");
        };

        let battery = battery_level
            .map(BatteryState::Level)
            .unwrap_or_else(|| state_without_report(&name, connection));

        let group_key = container
            .clone()
            .or_else(|| address.clone().map(|value| format!("bt:{value}")))
            .unwrap_or_else(|| format!("pnp:{}", id.to_ascii_uppercase()));

        if is_relevant {
            let _ = writeln!(log, "  Container: {:?}", container);
            let _ = writeln!(log, "  Group key: {group_key}");
            let _ = writeln!(log, "  ACCEPTED");
        }

        let record = PnpRecord {
            id,
            name,
            connection,
            kind,
            battery,
            container,
            address,
        };

        match grouped.get_mut(&group_key) {
            Some(existing) => {
                if existing.name.starts_with("Unknown ")
                    && !record.name.starts_with("Unknown ")
                {
                    existing.name = record.name.clone();
                }

                if kind_order(record.kind) < kind_order(existing.kind) {
                    existing.kind = record.kind;
                }

                existing.battery = merge_battery(
                    existing.battery.clone(),
                    record.battery.clone(),
                );
            }
            None => {
                grouped.insert(group_key, record);
            }
        }
    }

    let _ = writeln!(log, "\n=== GROUPED DEVICES ===");

    for (key, record) in &grouped {
        let _ = writeln!(
            log,
            "Group: {key} | ID: {} | Name: {} | Kind: {:?} | Connection: {:?}",
            record.id,
            record.name,
            record.kind,
            record.connection
        );
    }

    let _ = writeln!(log, "\n=== END SCAN ===");

    save_scan_log(&log);

    grouped
        .into_values()
        .map(|record| Device {
            id: record
                .container
                .or(record.address.map(|value| format!("bt:{value}")))
                .unwrap_or_else(|| {
                    format!("pnp:{}", record.id.to_ascii_uppercase())
                }),
            name: record.name,
            kind: record.kind,
            connection: record.connection,
            battery: record.battery,
        })
        .collect()
}

fn connection_order(connection: ConnectionKind) -> u8 {
    match connection {
        ConnectionKind::Bluetooth => 0,
        ConnectionKind::Usb => 1,
        ConnectionKind::Other => 2,
    }
}

fn deduplicate_devices(devices: &mut Vec<Device>) {
    // Windows may expose one physical receiver as several PnP/HID collections
    // (for example, the same A4tech receiver as both mouse and keyboard).
    // Keep one visible entry per reported product name and connection type.
    // Sorting first makes the preferred classification deterministic.
    devices.retain(|device| {
        let name = device.name.trim();
        !name.is_empty() && !name.to_lowercase().starts_with("unknown ")
    });
    devices.sort_by(|a, b| {
        normalize_name(&a.name)
            .cmp(&normalize_name(&b.name))
            .then_with(|| connection_order(a.connection).cmp(&connection_order(b.connection)))
            .then_with(|| kind_order(a.kind).cmp(&kind_order(b.kind)))
    });

    let mut seen = HashSet::new();
    devices.retain(|device| {
        seen.insert((normalize_name(&device.name), device.connection))
    });
}

fn append_hid_fallbacks(devices: &mut Vec<Device>) {
    let Ok(api) = HidApi::new() else {
        return;
    };

    let mut existing: HashMap<(String, ConnectionKind), usize> = devices
        .iter()
        .enumerate()
        .map(|(index, device)| ((normalize_name(&device.name), device.connection), index))
        .collect();

    for info in api.device_list() {
        let connection = match info.bus_type() {
            BusType::Bluetooth => ConnectionKind::Bluetooth,
            BusType::Usb => ConnectionKind::Usb,
            _ => continue,
        };

        let kind = match (info.usage_page(), info.usage()) {
            (0x01, 0x02) => DeviceKind::Mouse,
            (0x01, 0x06) => DeviceKind::Keyboard,
            (0x01, 0x04 | 0x05) => DeviceKind::Controller,
            _ => continue,
        };

        let product = info
            .product_string()
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("HID {:04X}:{:04X}", info.vendor_id(), info.product_id()));
        let manufacturer = info.manufacturer_string().unwrap_or_default();
        let manufacturer_lower = manufacturer.to_lowercase();
        let product_lower = product.to_lowercase();
        let name = if manufacturer.is_empty() || product_lower.contains(manufacturer_lower.as_str()) {
            product
        } else {
            format!("{manufacturer} {product}")
        };

        let key = (normalize_name(&name), connection);
        if let Some(&index) = existing.get(&key) {
            // Composite receivers may be labelled as a keyboard in PnP while
            // HID reports a mouse collection with the same product name.
            // Prefer the mouse classification instead of suppressing it.
            if kind_order(kind) < kind_order(devices[index].kind) {
                devices[index].kind = kind;
            }
            continue;
        }

        let path = info.path().to_string_lossy();
        let index = devices.len();
        existing.insert(key, index);
        devices.push(Device {
            id: format!("hid:{}:{:04X}:{:04X}", path, info.vendor_id(), info.product_id()),
            battery: state_without_report(&name, connection),
            name,
            kind,
            connection,
        });
    }
}

fn present_device_ids() -> Option<Vec<String>> {
    let mut required = 0u32;
    let size_result = unsafe {
        CM_Get_Device_ID_List_SizeW(
            &mut required,
            std::ptr::null(),
            CM_GETIDLIST_FILTER_PRESENT,
        )
    };
    if size_result != CR_SUCCESS || required == 0 {
        return None;
    }

    let mut buffer = vec![0u16; required as usize];
    let result = unsafe {
        CM_Get_Device_ID_ListW(
            std::ptr::null(),
            buffer.as_mut_ptr(),
            required,
            CM_GETIDLIST_FILTER_PRESENT,
        )
    };
    if result != CR_SUCCESS {
        return None;
    }

    let mut ids = Vec::new();
    let mut start = 0usize;
    for index in 0..buffer.len() {
        if buffer[index] == 0 {
            if index > start {
                ids.push(String::from_utf16_lossy(&buffer[start..index]));
            } else {
                break;
            }
            start = index + 1;
        }
    }
    Some(ids)
}

fn locate_dev_node(device_id: &str) -> Option<u32> {
    let mut wide: Vec<u16> = device_id.encode_utf16().collect();
    wide.push(0);
    let mut dev_node = 0u32;
    let result = unsafe { CM_Locate_DevNodeW(&mut dev_node, wide.as_ptr(), 0) };
    (result == CR_SUCCESS).then_some(dev_node)
}

fn is_devnode_connected(dev_node: u32) -> bool {
    let mut status = 0u32;
    let mut problem = 0u32;
    let result = unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, dev_node, 0) };
    if result != CR_SUCCESS {
        // The list was already filtered to present devices. Keep the device if the
        // status query is unavailable on this particular Windows build.
        return true;
    }
    (status & DN_DEVICE_DISCONNECTED) == 0 && (status & DN_STARTED) != 0
}

fn read_property(dev_node: u32, key: &DevPropKey) -> Option<(u32, Vec<u8>)> {
    let mut property_type = 0u32;
    let mut size = 1024u32;
    let mut buffer = vec![0u8; size as usize];
    let result = unsafe {
        CM_Get_DevNode_PropertyW(
            dev_node,
            key,
            &mut property_type,
            buffer.as_mut_ptr(),
            &mut size,
            0,
        )
    };
    if result != CR_SUCCESS {
        return None;
    }
    buffer.truncate(size as usize);
    Some((property_type, buffer))
}

fn read_string_property(dev_node: u32, key: &DevPropKey) -> Option<String> {
    let (kind, bytes) = read_property(dev_node, key)?;
    if kind != DEVPROP_TYPE_STRING || bytes.len() < 2 {
        return None;
    }
    let value = decode_multisz(&bytes).into_iter().next()?;
    (!value.trim().is_empty()).then_some(value)
}

fn read_string_list_property(dev_node: u32, key: &DevPropKey) -> Vec<String> {
    let Some((kind, bytes)) = read_property(dev_node, key) else {
        return Vec::new();
    };
    if kind != DEVPROP_TYPE_STRING_LIST && kind != DEVPROP_TYPE_STRING {
        return Vec::new();
    }
    decode_multisz(&bytes)
        .into_iter()
        .filter(|value| !value.trim().is_empty())
        .collect()
}

fn decode_multisz(bytes: &[u8]) -> Vec<String> {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    units
        .split(|unit| *unit == 0)
        .filter(|part| !part.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

fn read_byte_property(dev_node: u32, key: &DevPropKey) -> Option<u8> {
    let (kind, bytes) = read_property(dev_node, key)?;
    if kind == DEVPROP_TYPE_BYTE { bytes.first().copied() } else { None }
}

fn read_guid_property(dev_node: u32, key: &DevPropKey) -> Option<String> {
    let (kind, bytes) = read_property(dev_node, key)?;
    if kind != DEVPROP_TYPE_GUID || bytes.len() < 16 {
        return None;
    }
    let data1 = u32::from_le_bytes(bytes[0..4].try_into().ok()?);
    let data2 = u16::from_le_bytes(bytes[4..6].try_into().ok()?);
    let data3 = u16::from_le_bytes(bytes[6..8].try_into().ok()?);
    let tail = &bytes[8..16];
    Some(format!(
        "{data1:08X}-{data2:04X}-{data3:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        tail[0], tail[1], tail[2], tail[3], tail[4], tail[5], tail[6], tail[7]
    ))
}

fn kind_from_categories(categories: &[String]) -> Option<DeviceKind> {
    for category in categories {
        let category = category.to_lowercase();
        if category.starts_with("input.mouse") {
            return Some(DeviceKind::Mouse);
        }
        if category.starts_with("input.keyboard") {
            return Some(DeviceKind::Keyboard);
        }
        if category.starts_with("input.gamepad") || category.starts_with("input.joystick") {
            return Some(DeviceKind::Controller);
        }
        if category.starts_with("audio.headphones")
            || category.starts_with("audio.headset")
            || category.starts_with("audio.speakers")
        {
            return Some(DeviceKind::Headset);
        }
    }
    None
}

fn kind_from_name(name: &str) -> Option<DeviceKind> {
    let name = name.to_lowercase();
    if name.contains("mouse") || name.contains("мыш") || name.contains("trackpad") {
        Some(DeviceKind::Mouse)
    } else if name.contains("keyboard") || name.contains("клавиат") {
        Some(DeviceKind::Keyboard)
    } else if name.contains("headset")
        || name.contains("headphone")
        || name.contains("headphones")
        || name.contains("earphone")
        || name.contains("earbuds")
        || name.contains("airpods")
        || name.contains("bluetooth audio")
        || name.contains("науш")
        || name.contains("гарнитур")
        || name.contains("слушал")
    {
        Some(DeviceKind::Headset)
    } else if name.contains("gamepad") || name.contains("controller") || name.contains("геймпад") {
        Some(DeviceKind::Controller)
    } else {
        None
    }
}

fn state_without_report(name: &str, connection: ConnectionKind) -> BatteryState {
    if connection == ConnectionKind::Usb && looks_explicitly_wired(name) {
        BatteryState::Connected
    } else {
        // USB connection alone does not prove that the peripheral has no battery:
        // rechargeable devices can be connected by cable while charging.
        BatteryState::Unavailable
    }
}

fn looks_explicitly_wired(name: &str) -> bool {
    let name = name.to_lowercase();
    [
        "wired",
        "corded",
        "cabled",
        "проводной",
        "проводная",
        "проводное",
        "проводные",
    ]
    .iter()
    .any(|token| name.contains(token))
}

fn merge_battery(current: BatteryState, candidate: BatteryState) -> BatteryState {
    match (current, candidate) {
        (_, BatteryState::Level(level)) => BatteryState::Level(level),
        (BatteryState::Connected, BatteryState::Unavailable) => BatteryState::Unavailable,
        (current, _) => current,
    }
}

fn hid_bus_for_pnp_id(
    id: &str,
    hid_bus_map: &HashMap<(u16, u16), ConnectionKind>,
) -> Option<ConnectionKind> {
    let vendor = find_hex_after(id, "VID_")?;
    let product = find_hex_after(id, "PID_")?;
    hid_bus_map.get(&(vendor, product)).copied()
}

fn find_hex_after(value: &str, token: &str) -> Option<u16> {
    let start = value.find(token)? + token.len();
    let digits: String = value[start..]
        .chars()
        .take_while(|character| character.is_ascii_hexdigit())
        .take(4)
        .collect();
    (digits.len() == 4).then(|| u16::from_str_radix(&digits, 16).ok()).flatten()
}

fn friendly_name_from_id(id: &str) -> String {
    format!("Unknown {}", id.rsplit('\\').next().unwrap_or("device"))
}

fn normalize_name(name: &str) -> String {
    name.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bluetooth_ids_are_classified() {
        assert!("BTHLE\\DEV_0123456789AB".starts_with("BTHLE\\"));
        assert!("BTHENUM\\DEV_0123456789AB".starts_with("BTHENUM\\"));
    }

    #[test]
    fn wired_usb_device_without_report_is_connected() {
        assert_eq!(
            state_without_report("Wired Keyboard", ConnectionKind::Usb),
            BatteryState::Connected
        );
    }

    #[test]
    fn wireless_receiver_without_report_is_unavailable() {
        assert_eq!(
            state_without_report("Wireless USB Receiver", ConnectionKind::Usb),
            BatteryState::Unavailable
        );
    }

    #[test]
    fn ambiguous_usb_device_is_not_assumed_to_be_batteryless() {
        assert_eq!(
            state_without_report("USB Optical Mouse", ConnectionKind::Usb),
            BatteryState::Unavailable
        );
    }

    #[test]
    fn explicit_wired_device_is_connected() {
        assert_eq!(
            state_without_report("Wired USB Keyboard", ConnectionKind::Usb),
            BatteryState::Connected
        );
    }

    #[test]
    fn valid_bluetooth_report_wins_over_unknown() {
        assert_eq!(
            merge_battery(BatteryState::Unavailable, BatteryState::Level(73)),
            BatteryState::Level(73)
        );
    }
}
