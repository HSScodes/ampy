//! Command-line overrides for product dashboard settings.

use clap::{Parser, ValueEnum};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Skin {
    Classic,
    /// The layered dark-blue premium skin (named "aero" before settings
    /// schema 5; the alias keeps those files loading).
    #[serde(alias = "aero")]
    Light,
    /// Windows-98-style boxy beige skin with 3D bevels and pixel-art icons
    /// (named "win98" before the Ampy98 rebrand; aliases keep old files and
    /// CLI invocations working).
    #[serde(alias = "win98")]
    #[value(alias = "win98")]
    Ampy98,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Instant,
    Graph,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum DebugResolution {
    Pal,
    Ntsc,
}

#[derive(Debug, Parser)]
#[command(
    name = "ampy",
    version,
    about = "Hardware dashboard product workspace"
)]
pub struct Config {
    #[arg(long, value_enum)]
    pub mode: Option<Mode>,

    #[arg(long, value_enum)]
    pub skin: Option<Skin>,

    #[arg(long)]
    pub fps: Option<u32>,

    #[arg(long, action = clap::ArgAction::Set)]
    pub scanlines: Option<bool>,

    #[arg(long)]
    pub screen: Option<usize>,

    #[arg(long, value_enum)]
    pub debug_window: Option<DebugResolution>,

    /// Set by the start-with-system registry entry (see startup::sync), never
    /// by users: START MINIMIZED only applies to these autostart launches.
    /// A manual double-click must always show the window — booting straight
    /// to the tray reads as "the app didn't start".
    #[arg(long, hide = true)]
    pub autostart: bool,
}
