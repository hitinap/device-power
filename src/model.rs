use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BatteryState {
    /// A valid percentage reported by the device or Windows.
    Level(u8),
    /// The device is known to be wired and is treated as not having a battery.
    Connected,
    /// The device is connected, but no trustworthy battery value is available.
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    Mouse,
    Keyboard,
    Headset,
    Controller,
    Other,
}

impl DeviceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Mouse => "Мышь",
            Self::Keyboard => "Клавиатура",
            Self::Headset => "Наушники",
            Self::Controller => "Контроллер",
            Self::Other => "Устройство",
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::Mouse => "◉",
            Self::Keyboard => "⌨",
            Self::Headset => "♫",
            Self::Controller => "◇",
            Self::Other => "▣",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConnectionKind {
    Bluetooth,
    Usb,
    Other,
}

impl ConnectionKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bluetooth => "Bluetooth",
            Self::Usb => "USB",
            Self::Other => "Другое",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Device {
    /// Stable-ish identifier used to merge duplicate PnP/HID records.
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub connection: ConnectionKind,
    pub battery: BatteryState,
}

impl fmt::Display for DeviceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}
