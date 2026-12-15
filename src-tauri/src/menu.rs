//! The menu bar: in the Mac's menu bar, and under the title bar on Windows
//! and Linux. Each item sends a "menu" event with its id to the window,
//! which does the work (the same as the buttons and shortcuts there).

use tauri::menu::{AboutMetadata, Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Runtime};

fn item<R: Runtime>(app: &AppHandle<R>, id: &str, text: &str, accel: Option<&str>) -> tauri::Result<tauri::menu::MenuItem<R>> {
    let mut b = MenuItemBuilder::with_id(id, text);
    if let Some(a) = accel {
        b = b.accelerator(a);
    }
    b.build(app)
}

pub fn build<R: Runtime>(app: &AppHandle<R>, version: &str) -> tauri::Result<Menu<R>> {
    let mac = cfg!(target_os = "macos");
    let about = AboutMetadata {
        name: Some("Gleam Media Player".into()),
        version: Some(version.into()),
        copyright: Some("© 1980–2008 Seventh".into()),
        credits: Some("Built on open-source software, including Rockbox, butterchurn, ONNX Runtime and Whisper.".into()),
        ..Default::default()
    };

    let mut menu = MenuBuilder::new(app);

    if mac {
        let app_menu = SubmenuBuilder::new(app, "Gleam")
            .about(Some(about.clone()))
            .item(&item(app, "updates", "Check for Updates…", None)?)
            .separator()
            .item(&item(app, "settings", "Settings…", Some("Cmd+,"))?)
            .item(&item(app, "themes", "Theme Designer…", None)?)
            .separator()
            .services()
            .separator()
            .hide()
            .hide_others()
            .show_all()
            .separator()
            .quit()
            .build()?;
        menu = menu.item(&app_menu);
    }

    let mut file = SubmenuBuilder::new(app, "File")
        .item(&item(app, "new_playlist", "New Playlist", Some("CmdOrCtrl+N"))?)
        .item(&item(app, "new_smart", "New Smart Playlist…", Some("CmdOrCtrl+Alt+N"))?)
        .separator()
        .item(&item(app, "add_music", "Add Music…", Some("CmdOrCtrl+O"))?)
        .item(&item(app, "add_viz", "Add Visualizer or MilkDrop Preset…", None)?)
        .separator()
        .item(&item(app, "rescan", "Rescan Library", None)?)
        .item(&item(app, "fix_info", "Fix Missing Info…", None)?)
        .separator()
        .item(&item(app, "mini", "Mini Player", Some("CmdOrCtrl+Shift+M"))?);
    if !mac {
        file = file.separator().item(&item(app, "settings", "Settings…", Some("Ctrl+,"))?).separator().quit_with_text("Exit");
    } else {
        file = file.separator().close_window();
    }
    menu = menu.item(&file.build()?);

    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .separator()
        .item(&item(app, "find", "Find", Some("CmdOrCtrl+F"))?)
        .build()?;
    menu = menu.item(&edit);

    let rate = SubmenuBuilder::new(app, "Rating")
        .item(&item(app, "rate_0", "None", None)?)
        .item(&item(app, "rate_1", "★", None)?)
        .item(&item(app, "rate_2", "★★", None)?)
        .item(&item(app, "rate_3", "★★★", None)?)
        .item(&item(app, "rate_4", "★★★★", None)?)
        .item(&item(app, "rate_5", "★★★★★", None)?)
        .build()?;
    let song = SubmenuBuilder::new(app, "Song")
        .item(&item(app, "get_info", "Get Info", Some("CmdOrCtrl+I"))?)
        .item(&item(app, "look_up", "Look Up Song Info…", None)?)
        .item(&rate)
        .separator()
        .item(&item(app, "add_to_playlist", "Add to Playlist…", None)?)
        .item(&item(app, "analyze", "Analyze for Encore DJ", None)?)
        .separator()
        .item(&item(app, "reveal", if mac { "Show in Finder" } else { "Show in Folder" }, Some("CmdOrCtrl+Shift+R"))?)
        .build()?;
    menu = menu.item(&song);

    let controls = SubmenuBuilder::new(app, "Controls")
        .item(&item(app, "play", "Play / Pause", None)?)
        .item(&item(app, "next", "Next", Some("CmdOrCtrl+Right"))?)
        .item(&item(app, "prev", "Previous", Some("CmdOrCtrl+Left"))?)
        .separator()
        .item(&item(app, "vol_up", "Volume Up", Some("CmdOrCtrl+Up"))?)
        .item(&item(app, "vol_down", "Volume Down", Some("CmdOrCtrl+Down"))?)
        .separator()
        .item(&item(app, "dj", "Start or Stop Encore DJ", Some("CmdOrCtrl+D"))?)
        .item(&item(app, "dj_switch", "Switch It Up", Some("CmdOrCtrl+Shift+D"))?)
        .item(&item(app, "sing", "Sing", Some("CmdOrCtrl+K"))?)
        .item(&item(app, "effects", "Effects…", Some("CmdOrCtrl+E"))?)
        .build()?;
    menu = menu.item(&controls);

    let view = SubmenuBuilder::new(app, "View")
        .item(&item(app, "tab_home", "Home", Some("CmdOrCtrl+1"))?)
        .item(&item(app, "tab_nowplaying", "Now Playing", Some("CmdOrCtrl+2"))?)
        .item(&item(app, "tab_library", "Library", Some("CmdOrCtrl+3"))?)
        .item(&item(app, "tab_sync", "Sync", Some("CmdOrCtrl+4"))?)
        .separator()
        .item(&item(app, "lyrics", "Show Lyrics", Some("CmdOrCtrl+L"))?)
        .item(&item(app, "fullscreen_viz", "Full Screen Visualizer", Some("CmdOrCtrl+Shift+F"))?)
        .item(&item(app, "next_viz", "Next Visualizer", Some("CmdOrCtrl+T"))?)
        .separator()
        .item(&item(app, "albumgaze", "Albumgaze", Some("CmdOrCtrl+G"))?)
        .item(&item(app, "mood_map", "Mood Sphere", None)?)
        .item(&item(app, "videos", "Videos", None)?)
        .item(&item(app, "rewind", "Gleam Rewind", None)?)
        .item(&item(app, "more_viz", "More Visualizers…", None)?)
        .separator()
        .item(&item(app, "themes", "Theme Designer…", None)?)
        .build()?;
    menu = menu.item(&view);

    let mut window = SubmenuBuilder::new(app, "Window").minimize().maximize();
    window = window.separator().item(&item(app, "mini", "Mini Player", None)?).item(&item(app, "widget", "Desktop Widget", None)?);
    if mac {
        window = window.separator().bring_all_to_front();
    }
    menu = menu.item(&window.build()?);

    let mut help = SubmenuBuilder::new(app, "Help")
        .item(&item(app, "help", "Gleam Help", None)?)
        .item(&item(app, "shortcuts", "Keyboard Shortcuts", Some("CmdOrCtrl+/"))?)
        .item(&item(app, "whats_new", "What's New in This Version", None)?)
        .separator()
        .item(&item(app, "report", "Report a Problem…", None)?);
    if !mac {
        help = help.separator().item(&item(app, "updates", "Check for Updates…", None)?).about(Some(about));
    }
    menu = menu.item(&help.build()?);

    menu.build()
}
