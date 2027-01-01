// lib.rs

// #![feature(round_char_boundary)]
#![warn(clippy::large_futures)]

// #![allow(unused_imports)]
// #![allow(unused_variables)]

#[cfg(all(feature = "max7219", feature = "ws2812"))]
compile_error!("Enable exactly one display backend: 'max7219' or 'ws2812', not both.");
#[cfg(not(any(feature = "max7219", feature = "ws2812")))]
compile_error!("Enable exactly one display backend: 'max7219' or 'ws2812'.");

pub use std::{
    fmt, net,
    net::{Ipv4Addr, SocketAddr},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::SystemTime,
};

pub use anyhow::bail;
pub use apiserver::*;
pub use clock::*;
pub use config::*;
pub use display::*;
pub use esp_idf_hal::{gpio, peripherals::Peripherals, spi, units::FromValueType};
pub use esp_idf_svc::hal::spi::SpiDeviceDriver;
pub use font::*;
pub use jiff::{
    Timestamp, ZonedDateTime,
    civil::Date,
    tz::{Offset, TimeZone},
};
#[cfg(feature = "max7219")]
use max7219::{MAX7219, connectors::SpiConnector};
pub use mqtt::*;
pub use onewire::*;
pub use serde::Deserialize;
pub use state::*;
pub use timezone::Zone;
pub use tokio::{
    sync::{Mutex, RwLock},
    task,
    time::{Duration, sleep},
};
pub use tracing::*;
pub use wifi::*;

#[cfg(feature = "max7219")]
pub type LedMatrix<'a> = MAX7219<SpiConnector<SpiDeviceDriver<'a, spi::SpiDriver<'a>>>>;
#[cfg(feature = "ws2812")]
pub use ws2812::LedMatrix;

#[derive(Debug, Deserialize)]
pub struct Temperature {
    temperature: f32,
}

#[derive(Debug, Deserialize)]
pub struct MyMessage {
    msg: String,
}

#[derive(Debug, Deserialize)]
pub struct DisplayEnabled {
    state: bool,
}

#[derive(Debug, Deserialize)]
pub struct UpdateFirmware {
    url: String,
    /// Trust this CA for an https:// server, instead of the public ones.
    #[serde(default)]
    ca_pem: String,
    /// Accept any certificate from an https:// server.
    #[serde(default)]
    insecure: bool,
    /// Accept an older version.
    #[serde(default)]
    force: bool,
}

pub const FW_VERSION: &str = env!("CARGO_PKG_VERSION");
#[cfg(not(feature = "ws2812"))]
pub const DISPLAY_BACKEND: &str = "max7219";
#[cfg(feature = "ws2812")]
pub const DISPLAY_BACKEND: &str = "ws2812";
/// Project name in the app descriptor. An OTA image for the other display backend has another one and is refused.
#[cfg(not(feature = "ws2812"))]
pub const FW_PROJECT: &str = "esp32clock-max7219";
#[cfg(feature = "ws2812")]
pub const FW_PROJECT: &str = "esp32clock-ws2812";
pub const AP_MODE_NVS_KEY: &str = "boot_ap";
pub const AP_MODE_SSID: &str = "esp32clock";
pub const AP_MODE_IP_ADDR: net::Ipv4Addr = net::Ipv4Addr::new(10, 42, 42, 1);
pub const AP_MODE_IP_MASK: u8 = 24;

pub const SPIN: [char; 4] = ['|', '/', '-', '\\'];

pub const WEEKDAY_EN: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
pub const WEEKDAY_FI: [&str; 7] = ["Ma", "Ti", "Ke", "To", "Pe", "La", "Su"];

#[rustfmt::skip]
pub const MONTH_EN: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun",
    "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[rustfmt::skip]
pub const MONTH_FI: [&str; 12] = [
    "Tam", "Hel", "Maa", "Huh", "Tou", "Kes",
    "Hei", "Elo", "Syy", "Lok", "Mar", "Jou",
];

/*
#[rustfmt::skip]
pub const MONTH_FI: [&str; 12] = [
    "Tammi", "Helmi", "Maals", "Huhti", "Touko", "Kesä",
    "Heinä", "Elo", "Syys", "Loka", "Marrs", "Joulu",
];
*/

pub const NO_TEMP: f32 = -1000.0;

mod apiserver;
mod clock;
mod config;
mod display;
mod font;
mod latin9;
mod mqtt;
mod onewire;
pub mod ota;
mod state;
pub mod timezone;
mod version;
mod wifi;
#[cfg(feature = "ws2812")]
mod ws2812;

// EOF
