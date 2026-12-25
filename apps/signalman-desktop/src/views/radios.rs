use cambium::{button, el, text};
use signalman::comms_adapter::comms::ProtocolKind;

use crate::radios::{Keeping, address, line, name};
use crate::state::DesktopState;

use super::Child;

fn nothing() -> Child {
    Box::new(el("div", ()).attr("class", "empty-none"))
}

/// Says where the connected radio's conversations are kept, and lets its
/// person say that it is theirs.
pub(super) fn keeping(state: &DesktopState, protocol: ProtocolKind) -> Child {
    let radios = &state.message_store.radios;
    let radio = state.radio_owner(protocol).and_then(|owner| {
        let scope = owner.scope().ok()?;
        Some(address(&scope))
    });
    let Some(radio) = radio else {
        return nothing();
    };
    let kept = radios.keeping(&radio);
    let (id, said) = match kept {
        Keeping::Closed => (
            "closed",
            "This radio's conversations are on this device. Open your shared messages to keep them on your other devices too.",
        ),
        Keeping::Here => (
            "here",
            "This radio's conversations stay on this device. If the radio is yours, its messages can be kept on all your devices: those sent and received so far, and new ones. Only the device it is connected to sends.",
        ),
        Keeping::Asked => ("asked", "Asking Djinn to confirm that this radio is yours."),
        Keeping::Everywhere => (
            "everywhere",
            "You confirmed that this radio is yours. Its conversations are kept on all your devices.",
        ),
    };
    let confirm: Child = match kept {
        Keeping::Here => Box::new(
            button(
                "This radio is mine: keep its conversations on all my devices",
                move |s: &mut DesktopState, _| s.message_store.radios.confirm(radio),
            )
            .attr("class", "primary secondary")
            .attr("data-confirm-radio", name(&radio)),
        ),
        _ => nothing(),
    };
    let trouble: Child = match radios.trouble() {
        Some(trouble) => Box::new(el("div", text(trouble)).attr("class", "message-notice")),
        None => nothing(),
    };
    Box::new(
        el("div", (el("div", text(said)), confirm, trouble))
            .attr("role", "status")
            .attr("data-radio-kept", id),
    )
}

pub(super) fn elsewhere(state: &DesktopState, protocol: ProtocolKind) -> Child {
    let owner = state.radio_owner(protocol);
    let radios = state.message_store.radios.elsewhere(protocol, owner);
    if radios.is_empty() {
        return nothing();
    }
    let mut rows: Vec<Child> = Vec::new();
    for (radio, texts) in radios {
        let title = format!("From your other devices, by radio {}", name(&radio));
        rows.push(Box::new(
            el("div", text(title)).attr("class", "network-heading"),
        ));
        rows.extend(texts.iter().map(|text_| {
            Box::new(
                el("div", text(line(text_)))
                    .attr("class", "message-row")
                    .attr("data-shared-radio-text", text_.id.clone()),
            ) as Child
        }));
    }
    Box::new(el("div", rows).attr("role", "list"))
}
