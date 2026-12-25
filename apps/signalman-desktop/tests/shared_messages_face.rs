use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cambium_genet_winit_host::Harness;
use domain_store::Attached;
use genet_probe::Selector;
use signalman::message::MessagePeer;
use signalman_desktop::sharing::Sharing;
use signalman_desktop::state::{DesktopSection, DesktopState};
use signalman_desktop::views::Logic;
use signalman_desktop::{default_catalog_path, root, sheet};

#[test]
fn the_window_says_why_messages_stay_here_and_opens_them_when_asked() {
    let mut state = DesktopState::new(&default_catalog_path());
    let store = state.message_store.clone();
    let station = MessagePeer::new([1; 16], Some([2; 32]));
    store
        .link(station, Err("the vault is locked".into()))
        .unwrap();
    let tries = Arc::new(AtomicUsize::new(0));
    let counted = tries.clone();
    let folder = tempfile::tempdir().unwrap();
    let _sharing = Sharing::start(
        store.clone(),
        folder.path().to_path_buf(),
        Arc::new(|| {}),
        Box::new(|_| Err("no station is connected".into())),
        move || -> Result<(Attached, String), String> {
            counted.fetch_add(1, Ordering::SeqCst);
            Err("Djinn is closed".into())
        },
    )
    .unwrap();
    let waited = |done: &dyn Fn() -> bool| {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    waited(&|| store.standing().closed.is_some());

    state.show_section(DesktopSection::Messages);
    let mut window = Harness::new(sheet(), state, root as Logic);
    window.layout_at(1100.0, 900.0);
    window.with_surfaces(|surfaces| {
        for wording in ["Djinn is closed", "the vault is locked"] {
            assert!(genet_probe::text_present(surfaces, wording), "{wording}");
        }
    });
    assert_eq!(tries.load(Ordering::SeqCst), 1);
    let open = Selector::role("button").containing("Open shared messages");
    assert!(window.click_on(&open));
    waited(&|| tries.load(Ordering::SeqCst) == 2);
}
