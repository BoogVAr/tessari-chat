//! `SH4` headless `RootView` window tests for chat `Local` vs `Remote` location picker.

use gpui::TestAppContext;

use crate::app::{Message, NavSection};
use crate::ssh_state::location_chip_label;
use tessari_chat_types::RemoteTarget;

use super::ssh_settings_window_tests::{
    bounds_for, click_selector, fixture_host, mount_ssh, overlap_area, read_input, set_input,
};

fn select_first_chat(view: &gpui::Entity<super::RootView>, vtc: &mut gpui::VisualTestContext) {
    let chat = view
        .read_with(vtc, |v, _| v.state.chats.first().cloned())
        .unwrap_or_else(|| panic!("chat loaded in RootView"));
    view.update(vtc, |v, cx| {
        v.dispatch(Message::Nav(NavSection::Chats), cx);
        v.dispatch(Message::ChatsLoaded(vec![chat.clone()]), cx);
        v.dispatch(Message::SelectChat(chat.id()), cx);
    });
    vtc.run_until_parked();
}

#[gpui::test]
fn sh4_window_folder_bar_remote_picker_validation_and_local_switch(cx: &mut TestAppContext) {
    let hid = "00000000-0000-4000-8000-0000000000aa".to_string();
    let (view, vtc, store) = mount_ssh(cx, vec![fixture_host(&hid, "devbox")], Vec::new());
    select_first_chat(&view, vtc);
    let _ = store;
    let chip = bounds_for(vtc, "ssh-location-chip");
    assert!(
        f32::from(chip.size.width) > 0.0,
        "location chip rendered in folder_bar"
    );

    click_selector(vtc, "ssh-location-chip");
    assert!(
        view.read_with(vtc, |v, _| v.ssh_ui.picker_open),
        "chip click opens location panel"
    );
    let menu = bounds_for(vtc, "ssh-location-menu");
    let input = bounds_for(vtc, "composer-input");
    assert_eq!(
        overlap_area(menu, input),
        0.0,
        "location panel never overlaps composer input"
    );
    assert!(overlap_area(menu, menu) > 0.0, "self overlap control > 0");

    click_selector(vtc, "ssh-loc-remote");
    assert!(view.read_with(vtc, |v, _| v.ssh_ui.picker_remote));
    click_selector(vtc, &format!("ssh-loc-host-{hid}"));
    assert_eq!(
        view.read_with(vtc, |v, _| v.ssh_ui.picker_host_id.clone()),
        Some(hid.clone())
    );

    let dir_in = view.read_with(vtc, |v, _| v.ssh_inputs.remote_dir.clone());
    set_input(vtc, &dir_in, "/srv/app");
    let before_apply = view
        .read_with(vtc, |v, _| v.state.chats.first().cloned())
        .and_then(|c| c.remote_target().cloned());
    click_selector(vtc, "ssh-remote-apply");
    assert_eq!(
        view.read_with(vtc, |v, _| v.ssh_ui.picker_error.clone()),
        None,
        "valid absolute remote_dir must not set picker error (before chat had target: {before_apply:?})"
    );
    let expected_rt = RemoteTarget::new(&hid, "/srv/app").unwrap_or_else(|e| panic!("rt: {e}"));
    let saved = store.remote_saved_targets();
    assert_eq!(
        saved.last(),
        Some(&Some(expected_rt.clone())),
        "store persisted Remote target"
    );
    assert!(
        !view.read_with(vtc, |v, _| v.ssh_ui.picker_open),
        "picker closes after successful apply"
    );
    let current_target = view.read_with(vtc, |v, _| {
        v.state
            .chats
            .iter()
            .find(|c| {
                c.id().to_string() == v.state.current.map(|x| x.to_string()).unwrap_or_default()
            })
            .and_then(|c| c.remote_target().cloned())
    });
    assert_eq!(current_target, Some(expected_rt.clone()));

    click_selector(vtc, "ssh-location-chip");
    click_selector(vtc, "ssh-loc-remote");
    set_input(vtc, &dir_in, "~/bad-dir");
    let count_before = store.remote_set_count();
    click_selector(vtc, "ssh-remote-apply");
    assert_eq!(
        store.remote_set_count(),
        count_before,
        "invalid relative/tilde remote_dir must make 0 store writes"
    );
    bounds_for(vtc, "ssh-picker-error");
    assert!(view.read_with(vtc, |v, _| v.ssh_ui.picker_error.is_some()));

    click_selector(vtc, "ssh-loc-local");
    assert_eq!(
        store.remote_saved_targets().last(),
        Some(&None),
        "choosing Local persists None (local working folder restored)"
    );
    assert!(!view.read_with(vtc, |v, _| v.ssh_ui.picker_remote));
    let chip_text = {
        let target = view.read_with(vtc, |v, _| v.state.current).and_then(|cid| {
            view.read_with(vtc, |v, _| {
                v.state
                    .chats
                    .iter()
                    .find(|c| c.id() == cid)
                    .and_then(|c| c.remote_target().cloned())
            })
        });
        location_chip_label(target.as_ref(), &[])
    };
    assert_eq!(chip_text, "Local machine");
}

#[gpui::test]
fn sh4_window_folder_bar_remote_browse_lists_and_selects_subdirectory(cx: &mut TestAppContext) {
    let hid = "00000000-0000-4000-8000-0000000000bb".to_string();
    let (_view, vtc, store) = mount_ssh(cx, vec![fixture_host(&hid, "devbox")], Vec::new());
    select_first_chat(&_view, vtc);
    assert_eq!(store.list_remote_count(), 0);

    click_selector(vtc, "ssh-location-chip");
    click_selector(vtc, "ssh-loc-remote");
    click_selector(vtc, &format!("ssh-loc-host-{hid}"));
    assert_eq!(
        store.list_remote_count(),
        0,
        "selecting host alone does not browse"
    );

    let dir_in = _view.read_with(vtc, |v, _| v.ssh_inputs.remote_dir.clone());
    set_input(vtc, &dir_in, "/srv");
    click_selector(vtc, "ssh-remote-browse");
    assert_eq!(
        store.list_remote_count(),
        1,
        "Browse loads entries via store bridge once"
    );
    let q = store
        .last_remote_dir_query
        .lock()
        .ok()
        .and_then(|q| q.clone());
    assert_eq!(q, Some((hid.clone(), "/srv".to_string())));
    assert_eq!(
        _view.read_with(vtc, |v, _| v.ssh_ui.picker_entries.len()),
        2
    );
    bounds_for(vtc, "ssh-entry-0");
    bounds_for(vtc, "ssh-entry-1");

    click_selector(vtc, "ssh-entry-0");
    assert_eq!(
        read_input(vtc, &dir_in),
        "/srv/src",
        "clicking entry updates remote dir input"
    );
}
