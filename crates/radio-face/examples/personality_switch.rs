use std::{
    error::Error,
    fs::{self, File},
    io::BufWriter,
    path::{Path, PathBuf},
};

use embedded_graphics::{pixelcolor::Rgb888, prelude::*};
use radio_face::{
    DetailPolicy, EventKind, EventSource, HostSnapshot, HostState, IfacState, LocalStatus,
    NodeSummary, Page, PeerPath, PeerSummary, Personality, PowerSource, RadioProfile, RadioState,
    RxSummary, Screen, SleepState, Surface, Text, Theme, TxResult, UiEvent, WakeSource, render,
};

struct Citizenship {
    slug: &'static str,
    personality: Personality,
    firmware: &'static str,
    profile_name: &'static str,
    bandwidth_hz: u32,
    spreading_factor: u8,
    coding_rate_denominator: u8,
    sync_word: Option<u8>,
    event: &'static str,
}

const CITIZENSHIPS: [Citizenship; 4] = [
    Citizenship {
        slug: "1-retinue",
        personality: Personality::Retinue,
        firmware: "RETINUE V10",
        profile_name: "TRUNK",
        bandwidth_hz: 250_000,
        spreading_factor: 11,
        coding_rate_denominator: 5,
        sync_word: None,
        event: "HOME CHANNEL RESIDENT",
    },
    Citizenship {
        slug: "2-rnode",
        personality: Personality::RNode,
        firmware: "RNODE V10",
        profile_name: "HOST SET",
        bandwidth_hz: 250_000,
        spreading_factor: 11,
        coding_rate_denominator: 5,
        sync_word: None,
        event: "STOCK RNS DRIVING",
    },
    Citizenship {
        slug: "3-sennet",
        personality: Personality::Sennet,
        firmware: "SENNET V10",
        profile_name: "LONGFAST",
        bandwidth_hz: 250_000,
        spreading_factor: 11,
        coding_rate_denominator: 5,
        sync_word: Some(0x2b),
        event: "NEIGHBOR ASKS SENNET",
    },
    Citizenship {
        slug: "4-meshcore",
        personality: Personality::MeshCore,
        firmware: "TUCKET V10",
        profile_name: "MESHCORE",
        bandwidth_hz: 250_000,
        spreading_factor: 11,
        coding_rate_denominator: 5,
        sync_word: Some(0x12),
        event: "NEIGHBOR ASKS MESHCORE",
    },
];

fn main() -> Result<(), Box<dyn Error>> {
    let output = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target/radio-face-personalities"));
    fs::create_dir_all(&output)?;

    let pages = [
        ("status", Page::Status),
        ("radio", Page::Radio),
        ("traffic", Page::Traffic),
    ];

    for surface in [Surface::Oled128x64, Surface::Tft240x135] {
        for citizenship in &CITIZENSHIPS {
            let (local, host) = frame(citizenship);
            for (page_name, page) in pages {
                let mut canvas = Canvas::new(surface.size());
                render(
                    &mut canvas,
                    surface,
                    theme(surface),
                    Screen::Page(page),
                    &local,
                    Some(&host),
                )?;
                let prefix = match surface {
                    Surface::Oled128x64 => "oled-128x64",
                    Surface::Tft240x135 => "tft-240x135",
                };
                let path = output.join(format!("{prefix}-{}-{page_name}.png", citizenship.slug));
                write_png(&path, &canvas)?;
                println!("{}", path.display());
            }
        }
    }
    Ok(())
}

fn frame(citizenship: &Citizenship) -> (LocalStatus, HostSnapshot) {
    let local = LocalStatus {
        device_name: Text::empty(),
        board: Text::from_truncated("HELTEC V4"),
        firmware: Text::from_truncated(citizenship.firmware),
        uptime_secs: 14_719,
        radio: RadioState::Online,
        host: HostState::Attached,
        power_source: PowerSource::Usb,
        battery_percent: Some(73),
        millivolts: Some(3_920),
        display_on: true,
        sleep: SleepState::Disabled,
        last_wake: WakeSource::Radio,
        profile: RadioProfile {
            frequency_hz: Some(906_875_000),
            bandwidth_hz: Some(citizenship.bandwidth_hz),
            spreading_factor: Some(citizenship.spreading_factor),
            coding_rate_denominator: Some(citizenship.coding_rate_denominator),
            tx_power_dbm: Some(17),
            sync_word: citizenship.sync_word,
            name: Text::from_truncated(citizenship.profile_name),
        },
        tx_frames: 128,
        rx_frames: 342,
        last_rx: Some(RxSummary {
            frame_len: 243,
            rssi_dbm: -97,
            snr_tenths_db: 62,
        }),
        last_tx: TxResult::Sent { frame_len: 247 },
        fault: None,
        gnss: radio_face::GnssState::Absent,
    };
    let host = HostSnapshot {
        valid_for_secs: 15,
        personality: citizenship.personality,
        detail: DetailPolicy::Named,
        node: Some(NodeSummary {
            name: Text::from_truncated("HERALD"),
            address_tail: [0x4c, 0x9f, 0x03, 0xaa, 0x77, 0xe2, 0xbd, 0x08],
            fingerprint: [
                0x4c, 0x9f, 0x03, 0xaa, 0x77, 0xe2, 0x1b, 0x0d, 0x92, 0xc4, 0xe8, 0xf1, 0x5a, 0x36,
                0xbd, 0x08,
            ],
            role: Text::from_truncated("NODE"),
            uptime_secs: 13_700,
        }),
        link_count: 4,
        admitted_links: 2,
        queue_depth: 3,
        ifac: IfacState::On,
        peers: [
            Some(PeerSummary {
                name: Text::from_truncated("ESQUIRE"),
                path: PeerPath::Direct,
                age_secs: 120,
            }),
            Some(PeerSummary {
                name: Text::from_truncated("MARSHAL"),
                path: PeerPath::Direct,
                age_secs: 3_600,
            }),
            Some(PeerSummary {
                name: Text::from_truncated("OUTRIDER"),
                path: PeerPath::Via,
                age_secs: 720,
            }),
        ],
        peer_overflow: 1,
        event: Some(UiEvent {
            source: EventSource::Host,
            kind: EventKind::Info,
            text: Text::from_truncated(citizenship.event),
        }),
    };
    (local, host)
}

struct Canvas {
    size: Size,
    pixels: Vec<Rgb888>,
}

impl Canvas {
    fn new(size: Size) -> Self {
        Self {
            size,
            pixels: vec![Rgb888::BLACK; (size.width * size.height) as usize],
        }
    }

    fn rgb_bytes(&self) -> Vec<u8> {
        self.pixels
            .iter()
            .flat_map(|pixel| [pixel.r(), pixel.g(), pixel.b()])
            .collect()
    }
}

impl OriginDimensions for Canvas {
    fn size(&self) -> Size {
        self.size
    }
}

impl DrawTarget for Canvas {
    type Color = Rgb888;
    type Error = core::convert::Infallible;

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Self::Color>>,
    {
        for Pixel(point, color) in pixels {
            if point.x >= 0
                && point.y >= 0
                && point.x < self.size.width as i32
                && point.y < self.size.height as i32
            {
                let index = point.y as usize * self.size.width as usize + point.x as usize;
                self.pixels[index] = color;
            }
        }
        Ok(())
    }
}

fn theme(surface: Surface) -> Theme<Rgb888> {
    match surface {
        Surface::Oled128x64 => {
            Theme::new(Rgb888::BLACK, Rgb888::WHITE, Rgb888::WHITE, Rgb888::WHITE)
        }
        Surface::Tft240x135 => Theme::new(
            Rgb888::BLACK,
            Rgb888::new(238, 242, 255),
            Rgb888::new(128, 139, 156),
            Rgb888::new(255, 176, 0),
        ),
    }
}

fn write_png(path: &Path, canvas: &Canvas) -> Result<(), Box<dyn Error>> {
    let output = BufWriter::new(File::create(path)?);
    let mut encoder = png::Encoder::new(output, canvas.size.width, canvas.size.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&canvas.rgb_bytes())?;
    Ok(())
}
