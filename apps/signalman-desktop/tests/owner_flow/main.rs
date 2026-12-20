mod page_states;
mod semantic_input;
#[path = "../support/mod.rs"]
mod support;

use cambium_genet_winit_host::{Harness, HostHooks, Init, inert_hooks};
use linkboy::device::{BoardSelection, DeviceTransport, EvidenceConfidence, FirmwareState};
use linkboy::package::ProcessorKind;
use linkboy::{BoardFamily, DeviceObservation, HardwareFacts};
use signalman_desktop::state::{DesktopState, Request};
use signalman_desktop::views::{Child, Logic};
use signalman_desktop::{root, sheet};

type App = Harness<DesktopState, Logic, Child>;

const SIZE: (f32, f32) = (1100.0, 800.0);

fn state() -> DesktopState {
    let mut state = DesktopState::new(&support::synthetic_catalog());
    assert!(
        state.catalog_error.is_none(),
        "the repository index, staged with synthetic images, must verify: {:?}",
        state.catalog_error,
    );
    state.adopt_survey(vec![signalman::DeviceCandidate {
        port: "COM7".into(),
        board: Some("HeltecV4".into()),
        banner: "tulle/heltec-v4 phy online; version=0.0.1".into(),
        region: Some("US915".into()),
        channel: Some("modem".into()),
        known: true,
    }]);
    state
}

fn silent_state() -> DesktopState {
    let mut state = DesktopState::new(&support::synthetic_catalog());
    assert!(state.catalog_error.is_none());
    state.adopt_survey(vec![signalman::DeviceCandidate {
        port: "COM9".into(),
        board: None,
        banner: String::new(),
        region: None,
        channel: None,
        known: false,
    }]);
    state
}

fn harness(state: DesktopState) -> App {
    let hooks: HostHooks<DesktopState, Logic, Child> = HostHooks {
        prepare_presentation: Box::new(|_, _| None),
        focused_text: Box::new(signalman_desktop::focused_revision_field),
        close_request: Box::new(|ctx, _| {
            let mut disposition = None;
            ctx.runner
                .update(|state| disposition = Some(state.close_disposition()));
            disposition.expect("runner updates close disposition")
        }),
        ..inert_hooks()
    };
    let mut h = Harness::with_hooks(
        Init {
            state,
            logic: root as Logic,
            sheet: sheet(),
            fonts: Vec::new(),
            images: Vec::new(),
        },
        hooks,
    );
    h.layout_at(SIZE.0, SIZE.1);
    h
}

fn v4_observation() -> DeviceObservation {
    DeviceObservation {
        transport: DeviceTransport::SerialPort("COM7".into()),
        status_reply: Some("tulle/heltec-v4 phy online; version=0.0.1".into()),
        hardware: HardwareFacts {
            processor: Some(ProcessorKind::Esp32S3),
            flash_size: Some(16 * 1024 * 1024),
            bootloader: Some("esp-rom".into()),
            loader_route: Some("esp-rom".into()),
            bootloader_usb: None,
        },
        selected_board: Some(BoardSelection::owner_confirmed(
            BoardFamily::HeltecV4,
            "4.2",
        )),
        firmware: FirmwareState::Retinue {
            family: BoardFamily::HeltecV4,
        },
        confidence: EvidenceConfidence::OwnerConfirmed,
        contradictions: Vec::new(),
        native_node_state: linkboy::device::NativeNodeState::Unknown,
    }
}

fn settle(h: &mut App) {
    let mut worker = None;
    let wake: signalman::InstallerWake = std::sync::Arc::new(|| {});
    h.update(|state| {
        if let Some(request) = state.take_request() {
            signalman_desktop::flow::perform(state, request, &mut worker, wake.clone());
        }
    });
}

fn to_review(h: &mut App) {
    h.update(|state| {
        state
            .installer
            .choose_device(v4_observation())
            .expect("a fully-evidenced V4 observation is accepted");
        state.select_package(0);
        state.request(Request::ConfirmFirmware);
    });
    settle(h);
}

fn label_of(dom: &genet_scripted_dom::ScriptedDom, node: genet_scripted_dom::NodeId) -> String {
    use layout_dom_api::{LayoutDom as _, LocalName, Namespace};
    let own: String = dom
        .dom_children(node)
        .filter_map(|c| dom.text(c).map(str::to_string))
        .collect();
    if !own.is_empty() {
        return own;
    }
    dom.attribute(node, &Namespace::from(""), &LocalName::from("aria-label"))
        .unwrap_or_default()
        .to_string()
}
