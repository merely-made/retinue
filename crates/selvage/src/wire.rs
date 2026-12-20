pub const MESHTASTIC_SYNC_WORD: u8 = 0x2b;
pub const MESHCORE_SYNC_WORD: u8 = 0x12;

pub const CMD_TX: u8 = 0x01;
pub const CMD_CONFIG: u8 = 0x02;
pub const CMD_UI_SNAPSHOT: u8 = 0x03;
pub const CMD_EXCURSION: u8 = 0x06;

pub const EVENT_RX: u8 = 0x81;
pub const EVENT_TX: u8 = 0x82;
pub const EVENT_CONFIG: u8 = 0x83;
pub const EVENT_DIAGNOSTIC: u8 = 0x84;
pub const EVENT_UI_SNAPSHOT: u8 = 0x85;
pub const EVENT_EXCURSION: u8 = 0x87;

pub const CONFIG_COMMAND_LEN: usize = 16;
pub const EXCURSION_COMMAND_LEN: usize = CONFIG_COMMAND_LEN + 8;
pub const MAX_RADIO_FRAME_LEN: usize = 255;
pub const MAX_UI_SNAPSHOT_LEN: usize = 160;
pub const MAX_UI_SNAPSHOT_COMMAND_BODY_LEN: usize = 1 + 2 * MAX_UI_SNAPSHOT_LEN;
pub const MAX_UI_SNAPSHOT_COMMAND_LEN: usize = MAX_UI_SNAPSHOT_COMMAND_BODY_LEN + 1;
pub const MAX_COMMAND_LEN: usize = MAX_UI_SNAPSHOT_COMMAND_BODY_LEN;

pub const TX_ACCEPTED: u8 = 0;
pub const TX_RADIO_FAULT: u8 = 1;
pub const TX_UNKNOWN_COMMAND: u8 = 3;
pub const TX_TOO_LONG: u8 = 4;
pub const TX_TIMEOUT: u8 = 5;
pub const TX_NO_REGION: u8 = 6;
pub const TX_OVER_DUTY: u8 = 7;
pub const TX_CHANNEL_BUSY: u8 = 8;

pub const CONFIG_ACCEPTED: u8 = 0;
pub const CONFIG_MALFORMED: u8 = 1;
pub const CONFIG_UNSUPPORTED: u8 = 2;
pub const CONFIG_RADIO_FAULT: u8 = 3;
pub const CONFIG_OUT_OF_REGION: u8 = 4;

pub const UI_SNAPSHOT_ACCEPTED: u8 = 0;
pub const UI_SNAPSHOT_MALFORMED: u8 = 1;
pub const UI_SNAPSHOT_UNSUPPORTED_VERSION: u8 = 2;
pub const UI_SNAPSHOT_TOO_LONG: u8 = 3;

pub const WAKE_BYTE: u8 = 0x00;

const _: () =
    assert!(WAKE_BYTE != CMD_TX && WAKE_BYTE != CMD_CONFIG && WAKE_BYTE != CMD_UI_SNAPSHOT);
