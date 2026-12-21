//! Embedded BinaryLane brand logos, OS distribution SVGs, and Lucide-style UI icons.
//!
//! All PNG and SVG assets are compiled directly into the binary with `include_bytes!` and
//! decoded/rasterized once into `OnceLock<rune::Pixels>`.

use std::sync::OnceLock;

use rune::image::{png_rgba8, svg_rgba};
use rune::{Color, El, Pixels, SurfaceFit, el};

const LOGO_FULL_PNG: &[u8] = include_bytes!("../assets/logo-binarylane.png");
const LOGO_ICON_PNG: &[u8] = include_bytes!("../assets/icon-logo-binarylane.png");

const LOGO_FULL_ASPECT: f32 = 250.0 / 114.0;
const LOGO_ICON_ASPECT: f32 = 76.0 / 43.0;

const DISTRO_ALMA_SVG: &[u8] = include_bytes!("../assets/logos/alma.svg");
const DISTRO_BYO_SVG: &[u8] = include_bytes!("../assets/logos/byo.svg");
const DISTRO_CENTOS_SVG: &[u8] = include_bytes!("../assets/logos/centos.svg");
const DISTRO_CPANEL_SVG: &[u8] = include_bytes!("../assets/logos/cpanel.svg");
const DISTRO_DEBIAN_SVG: &[u8] = include_bytes!("../assets/logos/debian.svg");
const DISTRO_FEDORA_SVG: &[u8] = include_bytes!("../assets/logos/fedora.svg");
const DISTRO_FREEBSD_SVG: &[u8] = include_bytes!("../assets/logos/freebsd.svg");
const DISTRO_KDE_SVG: &[u8] = include_bytes!("../assets/logos/kde.svg");
const DISTRO_KDENEON_SVG: &[u8] = include_bytes!("../assets/logos/kdeneon.svg");
const DISTRO_OPENSUSE_SVG: &[u8] = include_bytes!("../assets/logos/opensuse.svg");
const DISTRO_ROCKY_SVG: &[u8] = include_bytes!("../assets/logos/rocky.svg");
const DISTRO_UBUNTU_SVG: &[u8] = include_bytes!("../assets/logos/ubuntu.svg");
const DISTRO_WINDOWS_SVG: &[u8] = include_bytes!("../assets/logos/windows.svg");

const DISTRO_RASTER_PX: u32 = 64;
const UI_ICON_RASTER_PX: u32 = 48;

fn decode_png_pixels(bytes: &[u8]) -> Pixels {
    match png_rgba8(bytes) {
        Ok(img) => {
            let (w, h) = img.dimensions();
            Pixels::from_rgba(w, h, img.into_raw())
        }
        Err(_) => Pixels::new(),
    }
}

fn decode_svg_pixels(bytes: &[u8], px: u32) -> Pixels {
    match svg_rgba(bytes, px) {
        Ok((w, h, rgba)) => Pixels::from_rgba(w, h, rgba),
        Err(_) => Pixels::new(),
    }
}

fn logo_full_pixels() -> &'static Pixels {
    static CACHE: OnceLock<Pixels> = OnceLock::new();
    CACHE.get_or_init(|| decode_png_pixels(LOGO_FULL_PNG))
}

fn logo_icon_pixels() -> &'static Pixels {
    static CACHE: OnceLock<Pixels> = OnceLock::new();
    CACHE.get_or_init(|| decode_png_pixels(LOGO_ICON_PNG))
}

/// Renders the full BinaryLane cloud + wordmark logo at the given height, preserving aspect ratio.
pub fn logo_full_el(height: f32) -> El {
    let w = (height * LOGO_FULL_ASPECT).max(1.0);
    el().size(w, height)
        .shrink()
        .pixels_fit(logo_full_pixels(), SurfaceFit::Fit)
}

/// Renders the BinaryLane cloud icon mark sized to `size` height, preserving aspect ratio.
pub fn logo_icon_el(size: f32) -> El {
    let w = (size * LOGO_ICON_ASPECT).max(1.0);
    el().size(w, size)
        .shrink()
        .pixels_fit(logo_icon_pixels(), SurfaceFit::Fit)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Distro {
    Alma,
    Byo,
    CentOs,
    Cpanel,
    Debian,
    Fedora,
    FreeBsd,
    Kde,
    KdeNeon,
    OpenSuse,
    Rocky,
    Ubuntu,
    Windows,
}

impl Distro {
    #[cfg(test)]
    const ALL: &'static [Distro] = &[
        Self::Alma,
        Self::Byo,
        Self::CentOs,
        Self::Cpanel,
        Self::Debian,
        Self::Fedora,
        Self::FreeBsd,
        Self::Kde,
        Self::KdeNeon,
        Self::OpenSuse,
        Self::Rocky,
        Self::Ubuntu,
        Self::Windows,
    ];

    fn from_distribution(distribution: Option<&str>) -> Self {
        let Some(raw) = distribution else {
            return Self::Byo;
        };
        match raw.trim().to_ascii_lowercase().as_str() {
            "ubuntu" => Self::Ubuntu,
            "centos" => Self::CentOs,
            "cpanel+whm" | "cpanel" => Self::Cpanel,
            "windows" => Self::Windows,
            "debian" => Self::Debian,
            "fedora" => Self::Fedora,
            "freebsd" => Self::FreeBsd,
            "opensuse" => Self::OpenSuse,
            "kde" => Self::Kde,
            "kdeneon" => Self::KdeNeon,
            "rocky" => Self::Rocky,
            "almalinux" | "alma" => Self::Alma,
            _ => Self::Byo,
        }
    }

    fn svg_bytes(self) -> &'static [u8] {
        match self {
            Self::Alma => DISTRO_ALMA_SVG,
            Self::Byo => DISTRO_BYO_SVG,
            Self::CentOs => DISTRO_CENTOS_SVG,
            Self::Cpanel => DISTRO_CPANEL_SVG,
            Self::Debian => DISTRO_DEBIAN_SVG,
            Self::Fedora => DISTRO_FEDORA_SVG,
            Self::FreeBsd => DISTRO_FREEBSD_SVG,
            Self::Kde => DISTRO_KDE_SVG,
            Self::KdeNeon => DISTRO_KDENEON_SVG,
            Self::OpenSuse => DISTRO_OPENSUSE_SVG,
            Self::Rocky => DISTRO_ROCKY_SVG,
            Self::Ubuntu => DISTRO_UBUNTU_SVG,
            Self::Windows => DISTRO_WINDOWS_SVG,
        }
    }

    fn pixels(self) -> &'static Pixels {
        static ALMA: OnceLock<Pixels> = OnceLock::new();
        static BYO: OnceLock<Pixels> = OnceLock::new();
        static CENTOS: OnceLock<Pixels> = OnceLock::new();
        static CPANEL: OnceLock<Pixels> = OnceLock::new();
        static DEBIAN: OnceLock<Pixels> = OnceLock::new();
        static FEDORA: OnceLock<Pixels> = OnceLock::new();
        static FREEBSD: OnceLock<Pixels> = OnceLock::new();
        static KDE: OnceLock<Pixels> = OnceLock::new();
        static KDENEON: OnceLock<Pixels> = OnceLock::new();
        static OPENSUSE: OnceLock<Pixels> = OnceLock::new();
        static ROCKY: OnceLock<Pixels> = OnceLock::new();
        static UBUNTU: OnceLock<Pixels> = OnceLock::new();
        static WINDOWS: OnceLock<Pixels> = OnceLock::new();

        let slot = match self {
            Self::Alma => &ALMA,
            Self::Byo => &BYO,
            Self::CentOs => &CENTOS,
            Self::Cpanel => &CPANEL,
            Self::Debian => &DEBIAN,
            Self::Fedora => &FEDORA,
            Self::FreeBsd => &FREEBSD,
            Self::Kde => &KDE,
            Self::KdeNeon => &KDENEON,
            Self::OpenSuse => &OPENSUSE,
            Self::Rocky => &ROCKY,
            Self::Ubuntu => &UBUNTU,
            Self::Windows => &WINDOWS,
        };
        slot.get_or_init(|| decode_svg_pixels(self.svg_bytes(), DISTRO_RASTER_PX))
    }
}

/// Renders the OS distribution logo matching BLDesk's `distroHelper.ts` lookup rules.
pub fn distro_logo_el(distribution: Option<&str>, size: f32) -> El {
    let distro = Distro::from_distribution(distribution);
    el().size(size, size)
        .shrink()
        .pixels_fit(distro.pixels(), SurfaceFit::Fit)
}

/// Crisp Lucide-style stroke SVG UI icons used across the shell and views.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UiIcon {
    Server,
    LayoutTemplate,
    Network,
    Shield,
    Layers,
    Waypoints,
    Activity,
    Heatmap,
    Globe,
    Archive,
    Key,
    Receipt,
    UserCircle,
    History,
    HelpCircle,
    Terminal,
    Search,
    Settings,
    Sun,
    Moon,
    ExternalLink,
    Plus,
    Refresh,
    Copy,
    Check,
    ChevronLeft,
    Power,
    RotateCw,
    Grid,
    List,
    ShieldCheck,
    KeyRound,
    Lock,
    Trash,
    Download,
    Filter,
    X,
    ArrowUpDown,
    Cpu,
    HardDrive,
    Link2,
}

impl UiIcon {
    pub const ALL: &'static [UiIcon] = &[
        Self::Server,
        Self::LayoutTemplate,
        Self::Network,
        Self::Shield,
        Self::Layers,
        Self::Waypoints,
        Self::Activity,
        Self::Heatmap,
        Self::Globe,
        Self::Archive,
        Self::Key,
        Self::Receipt,
        Self::UserCircle,
        Self::History,
        Self::HelpCircle,
        Self::Terminal,
        Self::Search,
        Self::Settings,
        Self::Sun,
        Self::Moon,
        Self::ExternalLink,
        Self::Plus,
        Self::Refresh,
        Self::Copy,
        Self::Check,
        Self::ChevronLeft,
        Self::Power,
        Self::RotateCw,
        Self::Grid,
        Self::List,
        Self::ShieldCheck,
        Self::KeyRound,
        Self::Lock,
        Self::Trash,
        Self::Download,
        Self::Filter,
        Self::X,
        Self::ArrowUpDown,
        Self::Cpu,
        Self::HardDrive,
        Self::Link2,
    ];

    fn svg_body(self) -> &'static str {
        match self {
            Self::Server => {
                r#"<rect width="20" height="8" x="2" y="2" rx="2" ry="2"/><rect width="20" height="8" x="2" y="14" rx="2" ry="2"/><line x1="6" x2="6.01" y1="6" y2="6"/><line x1="6" x2="6.01" y1="18" y2="18"/>"#
            }
            Self::LayoutTemplate => {
                r#"<rect width="18" height="7" x="3" y="3" rx="1"/><rect width="9" height="7" x="3" y="14" rx="1"/><rect width="5" height="7" x="16" y="14" rx="1"/>"#
            }
            Self::Network => {
                r#"<rect x="16" y="16" width="6" height="6" rx="1"/><rect x="2" y="16" width="6" height="6" rx="1"/><rect x="9" y="2" width="6" height="6" rx="1"/><path d="M5 16v-3a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v3"/><path d="M12 12V8"/>"#
            }
            Self::Shield => {
                r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/>"#
            }
            Self::Layers => {
                r#"<path d="m12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z"/><path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65"/><path d="m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65"/>"#
            }
            Self::Waypoints => {
                r#"<circle cx="12" cy="4.5" r="2.5"/><path d="m10.2 6.3-3.9 3.9"/><circle cx="4.5" cy="12" r="2.5"/><path d="M7 12h10"/><circle cx="19.5" cy="12" r="2.5"/><path d="m13.8 17.7 3.9-3.9"/><circle cx="12" cy="19.5" r="2.5"/>"#
            }
            Self::Activity => {
                r#"<path d="M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2"/>"#
            }
            Self::Heatmap => {
                r#"<path d="M12 16v5"/><path d="M16 14v7"/><path d="M20 10v11"/><path d="m22 3-8.646 8.646a.5.5 0 0 1-.708 0L9.354 8.354a.5.5 0 0 0-.707 0L2 15"/><path d="M4 18v3"/><path d="M8 14v7"/>"#
            }
            Self::Globe => {
                r#"<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/>"#
            }
            Self::Archive => {
                r#"<rect width="20" height="5" x="2" y="3" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/>"#
            }
            Self::Key => {
                r#"<path d="m15.5 7.5 2.3 2.3a1 1 0 0 0 1.4 0l2.1-2.1a1 1 0 0 0 0-1.4L19 4"/><path d="m21 2-9.6 9.6"/><circle cx="7.5" cy="15.5" r="5.5"/>"#
            }
            Self::Receipt => {
                r#"<path d="M4 2v20l2-1 2 1 2-1 2 1 2-1 2 1 2-1 2 1V2l-2 1-2-1-2 1-2-1-2 1-2-1-2 1Z"/><path d="M16 8h-6a2 2 0 1 0 0 4h4a2 2 0 1 1 0 4H8"/><path d="M12 17.5v-11"/>"#
            }
            Self::UserCircle => {
                r#"<circle cx="12" cy="12" r="10"/><circle cx="12" cy="10" r="3"/><path d="M7 20.662V19a2 2 0 0 1 2-2h6a2 2 0 0 1 2 2v1.662"/>"#
            }
            Self::History => {
                r#"<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M12 7v5l4 2"/>"#
            }
            Self::HelpCircle => {
                r#"<circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><path d="M12 17h.01"/>"#
            }
            Self::Terminal => {
                r#"<polyline points="4 17 10 11 4 5"/><line x1="12" x2="20" y1="19" y2="19"/>"#
            }
            Self::Search => r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>"#,
            Self::Settings => {
                r#"<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/>"#
            }
            Self::Sun => {
                r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/>"#
            }
            Self::Moon => r#"<path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/>"#,
            Self::ExternalLink => {
                r#"<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>"#
            }
            Self::Plus => r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#,
            Self::Refresh => {
                r#"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>"#
            }
            Self::Copy => {
                r#"<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#
            }
            Self::Check => r#"<path d="M20 6 9 17l-5-5"/>"#,
            Self::ChevronLeft => r#"<path d="m15 18-6-6 6-6"/>"#,
            Self::Power => r#"<path d="M12 2v10"/><path d="M18.4 6.6a9 9 0 1 1-12.77.04"/>"#,
            Self::RotateCw => {
                r#"<path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/>"#
            }
            Self::Grid => {
                r#"<rect width="7" height="7" x="3" y="3" rx="1"/><rect width="7" height="7" x="14" y="3" rx="1"/><rect width="7" height="7" x="14" y="14" rx="1"/><rect width="7" height="7" x="3" y="14" rx="1"/>"#
            }
            Self::List => {
                r#"<line x1="8" x2="21" y1="6" y2="6"/><line x1="8" x2="21" y1="12" y2="12"/><line x1="8" x2="21" y1="18" y2="18"/><line x1="3" x2="3.01" y1="6" y2="6"/><line x1="3" x2="3.01" y1="12" y2="12"/><line x1="3" x2="3.01" y1="18" y2="18"/>"#
            }
            Self::ShieldCheck => {
                r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="m9 12 2 2 4-4"/>"#
            }
            Self::KeyRound => {
                r##"<path d="M2.586 17.414A2 2 0 0 0 2 18.828V21a1 1 0 0 0 1 1h3a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h1a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h.172a2 2 0 0 0 1.414-.586l.814-.814a6.5 6.5 0 1 0-4-4z"/><circle cx="16.5" cy="7.5" r=".5" fill="#ffffff"/>"##
            }
            Self::Lock => {
                r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"#
            }
            Self::Trash => {
                r#"<path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/><line x1="10" x2="10" y1="11" y2="17"/><line x1="14" x2="14" y1="11" y2="17"/>"#
            }
            Self::Download => {
                r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" x2="12" y1="15" y2="3"/>"#
            }
            Self::Filter => r#"<polygon points="22 3 2 3 10 12.46 10 19 14 21 14 12.46 22 3"/>"#,
            Self::X => r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#,
            Self::ArrowUpDown => {
                r#"<path d="m21 16-4 4-4-4"/><path d="M17 20V4"/><path d="m3 8 4-4 4 4"/><path d="M7 4v16"/>"#
            }
            Self::Cpu => {
                r#"<rect width="16" height="16" x="4" y="4" rx="2"/><rect width="6" height="6" x="9" y="9" rx="1"/><path d="M15 2v2"/><path d="M15 20v2"/><path d="M2 15h2"/><path d="M2 9h2"/><path d="M20 15h2"/><path d="M20 9h2"/><path d="M9 2v2"/><path d="M9 20v2"/>"#
            }
            Self::HardDrive => {
                r#"<line x1="22" x2="2" y1="12" y2="12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><line x1="6" x2="6.01" y1="16" y2="16"/><line x1="10" x2="10.01" y1="16" y2="16"/>"#
            }
            Self::Link2 => {
                r#"<path d="M9 17H7A5 5 0 0 1 7 7h2"/><path d="M15 7h2a5 5 0 1 1 0 10h-2"/><line x1="8" x2="16" y1="12" y2="12"/>"#
            }
        }
    }

    fn svg_document(self) -> String {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{}</svg>"##,
            self.svg_body()
        )
    }

    fn pixels(self) -> &'static Pixels {
        static SERVER: OnceLock<Pixels> = OnceLock::new();
        static LAYOUT_TEMPLATE: OnceLock<Pixels> = OnceLock::new();
        static NETWORK: OnceLock<Pixels> = OnceLock::new();
        static SHIELD: OnceLock<Pixels> = OnceLock::new();
        static LAYERS: OnceLock<Pixels> = OnceLock::new();
        static WAYPOINTS: OnceLock<Pixels> = OnceLock::new();
        static ACTIVITY: OnceLock<Pixels> = OnceLock::new();
        static HEATMAP: OnceLock<Pixels> = OnceLock::new();
        static GLOBE: OnceLock<Pixels> = OnceLock::new();
        static ARCHIVE: OnceLock<Pixels> = OnceLock::new();
        static KEY: OnceLock<Pixels> = OnceLock::new();
        static RECEIPT: OnceLock<Pixels> = OnceLock::new();
        static USER_CIRCLE: OnceLock<Pixels> = OnceLock::new();
        static HISTORY: OnceLock<Pixels> = OnceLock::new();
        static HELP_CIRCLE: OnceLock<Pixels> = OnceLock::new();
        static TERMINAL: OnceLock<Pixels> = OnceLock::new();
        static SEARCH: OnceLock<Pixels> = OnceLock::new();
        static SETTINGS: OnceLock<Pixels> = OnceLock::new();
        static SUN: OnceLock<Pixels> = OnceLock::new();
        static MOON: OnceLock<Pixels> = OnceLock::new();
        static EXTERNAL_LINK: OnceLock<Pixels> = OnceLock::new();
        static PLUS: OnceLock<Pixels> = OnceLock::new();
        static REFRESH: OnceLock<Pixels> = OnceLock::new();
        static COPY: OnceLock<Pixels> = OnceLock::new();
        static CHECK: OnceLock<Pixels> = OnceLock::new();
        static CHEVRON_LEFT: OnceLock<Pixels> = OnceLock::new();
        static POWER: OnceLock<Pixels> = OnceLock::new();
        static ROTATE_CW: OnceLock<Pixels> = OnceLock::new();
        static GRID: OnceLock<Pixels> = OnceLock::new();
        static LIST: OnceLock<Pixels> = OnceLock::new();
        static SHIELD_CHECK: OnceLock<Pixels> = OnceLock::new();
        static KEY_ROUND: OnceLock<Pixels> = OnceLock::new();
        static LOCK: OnceLock<Pixels> = OnceLock::new();
        static TRASH: OnceLock<Pixels> = OnceLock::new();
        static DOWNLOAD: OnceLock<Pixels> = OnceLock::new();
        static FILTER: OnceLock<Pixels> = OnceLock::new();
        static X: OnceLock<Pixels> = OnceLock::new();
        static ARROW_UP_DOWN: OnceLock<Pixels> = OnceLock::new();
        static CPU: OnceLock<Pixels> = OnceLock::new();
        static HARD_DRIVE: OnceLock<Pixels> = OnceLock::new();
        static LINK2: OnceLock<Pixels> = OnceLock::new();

        let slot = match self {
            Self::Server => &SERVER,
            Self::LayoutTemplate => &LAYOUT_TEMPLATE,
            Self::Network => &NETWORK,
            Self::Shield => &SHIELD,
            Self::Layers => &LAYERS,
            Self::Waypoints => &WAYPOINTS,
            Self::Activity => &ACTIVITY,
            Self::Heatmap => &HEATMAP,
            Self::Globe => &GLOBE,
            Self::Archive => &ARCHIVE,
            Self::Key => &KEY,
            Self::Receipt => &RECEIPT,
            Self::UserCircle => &USER_CIRCLE,
            Self::History => &HISTORY,
            Self::HelpCircle => &HELP_CIRCLE,
            Self::Terminal => &TERMINAL,
            Self::Search => &SEARCH,
            Self::Settings => &SETTINGS,
            Self::Sun => &SUN,
            Self::Moon => &MOON,
            Self::ExternalLink => &EXTERNAL_LINK,
            Self::Plus => &PLUS,
            Self::Refresh => &REFRESH,
            Self::Copy => &COPY,
            Self::Check => &CHECK,
            Self::ChevronLeft => &CHEVRON_LEFT,
            Self::Power => &POWER,
            Self::RotateCw => &ROTATE_CW,
            Self::Grid => &GRID,
            Self::List => &LIST,
            Self::ShieldCheck => &SHIELD_CHECK,
            Self::KeyRound => &KEY_ROUND,
            Self::Lock => &LOCK,
            Self::Trash => &TRASH,
            Self::Download => &DOWNLOAD,
            Self::Filter => &FILTER,
            Self::X => &X,
            Self::ArrowUpDown => &ARROW_UP_DOWN,
            Self::Cpu => &CPU,
            Self::HardDrive => &HARD_DRIVE,
            Self::Link2 => &LINK2,
        };
        slot.get_or_init(|| decode_svg_pixels(self.svg_document().as_bytes(), UI_ICON_RASTER_PX))
    }
}

/// Renders a tinted Lucide-style stroke SVG UI icon at `size × size`.
pub fn ui_icon(icon: UiIcon, size: f32, color: Color) -> El {
    el().size(size, size)
        .shrink()
        .pixels_fit(icon.pixels(), SurfaceFit::Fit)
        .pixels_tint(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_visible_alpha(rgba: &[u8]) -> bool {
        rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0)
    }

    #[test]
    fn brand_png_logos_decode_non_empty() {
        let full = png_rgba8(LOGO_FULL_PNG).expect("logo-binarylane.png must decode");
        assert!(full.width() > 0 && full.height() > 0);
        assert!(has_visible_alpha(&full.into_raw()));

        let icon = png_rgba8(LOGO_ICON_PNG).expect("icon-logo-binarylane.png must decode");
        assert!(icon.width() > 0 && icon.height() > 0);
        assert!(has_visible_alpha(&icon.into_raw()));

        let _ = logo_full_el(28.0);
        let _ = logo_icon_el(20.0);
    }

    #[test]
    fn all_13_distro_svgs_rasterize_non_empty() {
        assert_eq!(Distro::ALL.len(), 13);
        for &distro in Distro::ALL {
            let (w, h, rgba) = svg_rgba(distro.svg_bytes(), DISTRO_RASTER_PX)
                .unwrap_or_else(|e| panic!("{distro:?} SVG failed to rasterize: {e}"));
            assert!(w > 0 && h > 0, "{distro:?} had zero dimensions");
            assert_eq!(rgba.len(), (w * h * 4) as usize);
            assert!(
                has_visible_alpha(&rgba),
                "{distro:?} rendered fully transparent"
            );
        }
        assert_eq!(Distro::from_distribution(Some("Ubuntu")), Distro::Ubuntu);
        assert_eq!(
            Distro::from_distribution(Some("cpanel+whm")),
            Distro::Cpanel
        );
        assert_eq!(Distro::from_distribution(Some("cpanel")), Distro::Cpanel);
        assert_eq!(Distro::from_distribution(Some("AlmaLinux")), Distro::Alma);
        assert_eq!(Distro::from_distribution(Some("alma")), Distro::Alma);
        assert_eq!(Distro::from_distribution(Some("unknown-os")), Distro::Byo);
        assert_eq!(Distro::from_distribution(None), Distro::Byo);
        let _ = distro_logo_el(Some("Debian"), 24.0);
    }

    #[test]
    fn all_ui_icons_rasterize_non_empty() {
        assert_eq!(UiIcon::ALL.len(), 41);
        for &icon in UiIcon::ALL {
            let doc = icon.svg_document();
            let (w, h, rgba) = svg_rgba(doc.as_bytes(), UI_ICON_RASTER_PX)
                .unwrap_or_else(|e| panic!("{icon:?} SVG failed to rasterize: {e}"));
            assert!(w > 0 && h > 0, "{icon:?} had zero dimensions");
            assert_eq!(rgba.len(), (w * h * 4) as usize);
            assert!(
                has_visible_alpha(&rgba),
                "{icon:?} rendered fully transparent"
            );
            let _ = ui_icon(icon, 16.0, Color::WHITE);
        }
    }
}
