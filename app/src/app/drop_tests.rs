use super::*;
use std::fs;

fn finish(ui: &MainWindow) {
    let timer = slint::Timer::default();
    let weak = ui.as_weak();
    let start = std::time::Instant::now();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(15),
        move || {
            let ui = weak.upgrade().unwrap();
            if !(ui.get_opening() || ui.get_saving() || ui.get_importing())
                || start.elapsed() > Duration::from_secs(8)
            {
                slint::quit_event_loop().unwrap();
            }
        },
    );
    slint::run_event_loop_until_quit().unwrap();
    assert!(!ui.get_opening() && !ui.get_saving() && !ui.get_importing());
}

#[test]
fn preview_dropped_recordings() {
    use WindowEvent::{DroppedFile, HoveredFile, HoveredFileCancelled};
    let temp = tempfile::tempdir().unwrap();
    let native = temp.path().join("Повтор без расширения");
    let bad = temp.path().join("broken.mkxr");
    let records = temp.path().join("records");
    fs::write(
        &native,
        include_bytes!("../../../crates/record/testdata/native-preview.bin"),
    )
    .unwrap();
    fs::write(&bad, b"bad").unwrap();
    let ui = MainWindow::new().unwrap();
    super::notices::install(&ui);
    ui.set_archive_dir(records.to_str().unwrap().into());
    let mut handler = file_drops(&ui);
    let mut send = |event| handler(ui.window(), &event);

    send(HoveredFile(native.clone()));
    assert_eq!(ui.get_drag_count(), 1);
    send(HoveredFileCancelled);
    assert_eq!(ui.get_drag_count(), 0);
    send(HoveredFile(native.clone()));
    send(HoveredFile(bad.clone()));
    assert_eq!(ui.get_drag_count(), 2);
    send(DroppedFile(native.clone()));
    send(DroppedFile(bad.clone()));
    assert!(!ui.get_opening());
    assert!(ui.get_toast_text().contains("одну запись"));

    ui.invoke_dismiss_notice(ui.get_toast_id());
    ui.set_edit_file("busy.mkxr".into());
    send(DroppedFile(native.clone()));
    assert!(!ui.get_opening());
    ui.set_edit_file(SharedString::default());
    send(DroppedFile(bad.clone()));
    finish(&ui);
    assert!(ui.get_preview_title().is_empty());
    assert!(ui.get_toast_text().contains("повреждён"));
    ui.invoke_dismiss_notice(ui.get_toast_id());

    send(HoveredFile(native.clone()));
    send(DroppedFile(native));
    send(DroppedFile(bad.clone()));
    finish(&ui);
    assert!(ui.get_preview_title().contains("Оригинальная запись"));
    assert!(ui.get_card().p1.score.is_empty());
    assert!(!ui.get_card().p2.won);
    assert!(!records.exists());
    ui.invoke_preview_action(1);
    finish(&ui);
    let saved = fs::read_dir(&records)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "mkxr"))
        .unwrap();
    let downloads = temp.path().join("Downloads");
    fs::create_dir(&downloads).unwrap();
    let external = downloads.join("Матч 1.mkxr");
    let renamed = downloads.join("Повтор.rec");
    let original = fs::read(&saved).unwrap();
    fs::write(&external, &original).unwrap();
    fs::write(&renamed, &original).unwrap();
    let empty = temp.path().join("empty");
    ui.set_archive_dir(empty.to_str().unwrap().into());

    // Same preview entry point used after selecting a file in the dialog.
    preview_file(&ui, external.clone());
    finish(&ui);
    assert!(ui.get_preview_title().contains("Запись MKXR"));
    assert!(ui.get_card_caption().contains("Test"));
    let title = ui.get_preview_title();
    assert!(!title.is_empty());
    ui.invoke_preview_action(0);
    send(DroppedFile(renamed.clone()));
    finish(&ui);
    assert_eq!(title, ui.get_preview_title());
    assert!(ui.get_preview_title().contains("Запись MKXR"));
    ui.invoke_preview_action(0);

    // Two physical copies of one recording can carry different scores and identities.
    let mut file = mkx_record::Mkxr::from_bytes(&original).unwrap();
    file.meta.players = [1, 2].map(|id| Player {
        name: Some(format!("Test{id}")),
        steam_id: Some(mkx_ui::viewer_id(id)),
    });
    file.match_data = Some(MatchData::parse(&[1, 2, 0, 0, 2, 1, 1, 0, 1, 2, 0, 0]).unwrap());
    let scored = downloads.join("scored.mkxr");
    fs::write(&scored, file.to_bytes()).unwrap();
    ui.set_viewer(mkx_ui::viewer_id(1).into());
    preview_file(&ui, scored);
    finish(&ui);
    let card = ui.get_card();
    assert!(card.p1.mine && !card.p2.mine);
    assert!(!card.p1.won && card.p2.won);
    assert_eq!(card.p1.score, "1");
    assert_eq!(card.p2.score, "2");
    ui.set_viewer(mkx_ui::viewer_id(2).into());
    ui.invoke_refresh_card();
    let card = ui.get_card();
    assert!(card.p2.mine && !card.p1.mine);
    assert_eq!(card.p1.nick, "Test1");
    ui.invoke_preview_action(0);

    let mut broken = original.clone();
    *broken.last_mut().unwrap() ^= 1;
    let mut future = original.clone();
    future[4..6].copy_from_slice(&2u16.to_le_bytes());
    for (bytes, expected) in [
        (broken.as_slice(), "повреждён"),
        (future.as_slice(), "новая версия MKX Hub"),
        (
            include_bytes!("../../../crates/record/testdata/native-unsupported.bin").as_slice(),
            "версии игры",
        ),
        (
            include_bytes!("../../../crates/record/testdata/native-mirror.bin").as_slice(),
            "потока",
        ),
    ] {
        fs::write(&bad, bytes).unwrap();
        send(DroppedFile(bad.clone()));
        finish(&ui);
        assert!(ui.get_preview_title().is_empty());
        assert!(
            ui.get_toast_text().contains(expected),
            "{}",
            ui.get_toast_text()
        );
        ui.invoke_dismiss_notice(ui.get_toast_id());
        assert!(ui.get_can_open());
    }
    assert!(!empty.exists());
    assert_eq!(fs::read(external).unwrap(), original);
    assert_eq!(fs::read(renamed).unwrap(), original);
    send(DroppedFile(saved));
    finish(&ui);
    let card = ui.get_card();
    assert!(!card.p1.mine && !card.p2.mine && !card.p2.won);
    assert!(card.p1.score.is_empty() && card.p2.score.is_empty());
    assert!(ui.get_preview_title().contains("Запись MKXR"));
    ui.invoke_preview_action(0);
    assert!(ui.get_can_open());

    let incoming = temp.path().join("batch");
    fs::create_dir(&incoming).unwrap();
    fs::write(incoming.join("good.mkxr"), &original).unwrap();
    fs::write(incoming.join("broken.mkxr"), b"broken").unwrap();
    let destination = temp.path().join("imported");
    import_recordings(&ui, destination.clone(), Some(incoming.clone()));
    assert!(ui.get_importing() && ui.get_folder_import() && !ui.get_can_open());
    finish(&ui);
    assert!(ui.get_can_open() && !ui.get_folder_import());
    assert_eq!(mkx_archive::scan(&destination).len(), 1);
    assert_eq!(fs::read(incoming.join("good.mkxr")).unwrap(), original);
    assert!(ui.get_toast_text().contains("Добавлено: 1"));
    assert!(ui.get_toast_text().contains("Ошибок: 1"));
}
