//! Layout tests: every page drawn headless at the smallest window, in every language, and
//! checked for text that leaves the window, is cut at the side by its clip, or runs into
//! other text. With `MELON_SNAPSHOTS=<dir>` each page is also written there as a PNG.

use super::heads::Heads;
use super::kit::paint::{Painter, TextRun, Textures};
use super::kit::{Cx, Input, Popup, Rect, theme};
use super::overlay::{CrashReport, Progress};
use super::shell::{Page, Purpose, Shell, Status};
use super::welcome::Welcome;
use crate::lang::{LANGUAGES, Strings};
use crate::store::instances::{self, Engine};
use image::RgbaImage;
use melon_base::gfx::TextureId;
use melon_base::gfx::ascii8;
use melon_base::gfx::quad::DrawList;
use std::path::{Path, PathBuf};

/// The window's smallest size in GUI pixels (`launcher::MIN_GUI`).
const SMALLEST: (f32, f32) = crate::launcher::MIN_GUI;
/// The default window, in GUI pixels.
const DEFAULT: (f32, f32) = (640.0, 360.0);
/// Physical pixels per GUI pixel in the PNGs.
const SCALE: u32 = 2;

/// One texture for fills and glyphs, as the launcher has it.
const TEXTURES: Textures = Textures {
    white: TextureId(1),
    font: TextureId(1),
};

/// A temporary launcher folder with long names in it, removed on drop.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("melon-snapshot-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What a page is drawn with.
struct World {
    shell: Shell,
    heads: Heads,
    progress: Option<Progress>,
    crash: Option<CrashReport>,
}

fn world(home: &Path) -> World {
    // A finished setup, so the instances show.
    std::fs::write(home.join("launcher.json"), r#"{"welcome":false}"#).unwrap();
    instances::init(home);
    instances::create(home, "Survival with a rather long name 1-21", Engine::Melon).unwrap();
    let java = instances::create(home, "Vanilla Java Edition Hardcore", Engine::Java).unwrap();
    let mut shell = Shell::new(home);
    for name in ["Notch", "a_rather_long_name_"] {
        shell.accounts.add_offline(name);
    }
    shell.select(&java.id);
    World {
        heads: Heads::new(home),
        shell,
        progress: None,
        crash: None,
    }
}

/// One frame of `world`, as the launcher's loop draws it.
fn frame(
    world: &mut World,
    strings: &Strings,
    size: (f32, f32),
    list: &mut DrawList,
) -> Vec<TextRun> {
    list.clear();
    let input = Input {
        mouse: (-100.0, -100.0),
        ..Input::default()
    };
    let mut popup = Popup::default();
    let mut painter = Painter::new(list, TEXTURES, size);
    let mut cx = Cx::new(&mut painter, strings, &input, &mut popup);
    let status = Status {
        busy: false,
        running: None,
        restoring: false,
        catalog_checked: true,
        heads: &world.heads,
    };
    let _ = world.shell.frame(&mut cx, &status, false);
    cx.active = true;
    if let Some(progress) = &world.progress {
        progress.frame(&mut cx);
    }
    if let Some(crash) = &world.crash {
        crash.frame(&mut cx);
    }
    cx.finish();
    std::mem::take(&mut painter.runs)
}

/// The pages and dialogs to look at: a name and how to get there from the instances.
type Setup = fn(&mut World, &Strings, &mut DrawList);

fn pages() -> Vec<(String, Setup)> {
    let mut pages: Vec<(String, Setup)> = vec![
        ("main-java".into(), |_, _, _| {}),
        ("main-melon".into(), |w, _, _| {
            w.shell.select(instances::MELON);
        }),
        ("main-fabric".into(), |w, _, _| {
            let java = w.shell.settings.instance.clone().unwrap_or_default();
            let loader = Some(crate::loaders::Loader::Fabric);
            instances::set_java_loader(&w.shell.home, &java, loader, Some("0.20.1".into()))
                .unwrap();
            w.shell.reload();
        }),
        ("main-groups".into(), |w, _, _| {
            let java = w.shell.settings.instance.clone().unwrap_or_default();
            instances::set_group(&w.shell.home, &java, "Hardcore and friends").unwrap();
            w.shell.settings.groups = vec!["Default".into(), "An empty group to drop into".into()];
            w.shell.reload();
        }),
        ("prompt-group".into(), |w, strings, list| {
            with_cx(strings, list, |cx| {
                w.shell.open_prompt(cx, Purpose::NewGroup, "");
            });
        }),
        ("accounts".into(), |w, _, _| w.shell.page = Page::Accounts),
        ("content".into(), |w, _, _| {
            w.shell.select(instances::MELON);
            w.shell.page = Page::Content;
        }),
        ("content-java".into(), |w, _, _| {
            let java = w.shell.settings.instance.clone().unwrap_or_default();
            let loader = Some(crate::loaders::Loader::NeoForge);
            instances::set_java_loader(&w.shell.home, &java, loader, None).unwrap();
            w.shell.reload();
            w.shell.page = Page::Content;
        }),
        ("content-java-browse".into(), |w, _, _| {
            let java = w.shell.settings.instance.clone().unwrap_or_default();
            let loader = Some(crate::loaders::Loader::Quilt);
            instances::set_java_loader(&w.shell.home, &java, loader, None).unwrap();
            w.shell.reload();
            w.shell.page = Page::Content;
            let hit = |slug: &str, title: &str| crate::web::modrinth::Hit {
                project_id: slug.into(),
                slug: slug.into(),
                title: title.into(),
                description: "Makes the game faster without changing how it looks".into(),
                author: "someone".into(),
                downloads: 123_456,
                icon_url: None,
                categories: ["fabric", "forge", "neoforge", "quilt", "optimization"]
                    .map(String::from)
                    .to_vec(),
                project_type: "mod".into(),
            };
            w.shell.content.show_java_mods_found(vec![
                hit("sodium", "Sodium"),
                hit("a-mod", "A mod with a rather long name for the row"),
            ]);
        }),
        ("rust-guide".into(), |w, _, _| w.shell.rust_guide = true),
        ("welcome-client".into(), |w, _, _| {
            w.shell.welcome = Some(Welcome::new());
        }),
        ("welcome-account".into(), |w, _, _| {
            w.shell.welcome = Some(Welcome::new().at_account_step());
        }),
        ("prompt".into(), |w, strings, list| {
            with_cx(strings, list, |cx| {
                w.shell.open_prompt(cx, Purpose::NewInstance, "");
            });
        }),
        ("provider".into(), |w, strings, list| {
            with_cx(strings, list, |cx| w.shell.open_provider_dialog(cx, None));
        }),
        ("progress".into(), |w, strings, _| {
            let mut progress = Progress::new(
                strings.get("job.install.title"),
                strings.get("job.install.working"),
                strings.get("job.install.failed"),
            );
            progress.push("GET https://piston-data.mojang.com/v1/objects/e877b6a0/client.jar");
            progress.set_bytes((12_345_678, 45_000_000));
            progress.fail("Connection refused (os error 111): the download could not be reached after 3 attempts".into());
            w.progress = Some(progress);
        }),
        ("crash".into(), |w, _, _| {
            w.crash = Some(CrashReport {
                code: "1".into(),
                diagnosis: None,
                lines: vec![
                    "[12:00:01] [Render thread/ERROR]: java.lang.IllegalStateException: something went wrong in a very long line that goes on".into();
                    12
                ],
                log: PathBuf::from("/home/someone/.local/share/melon/logs/latest.log"),
            });
        }),
    ];
    for tab in 0..super::settings_menu::SettingsMenu::TAB_COUNT {
        pages.push((format!("settings-{tab}"), |w, _, _| {
            w.shell.page = Page::Settings
        }));
    }
    pages
}

/// Runs `f` with a throwaway frame, for setups that need a [`Cx`].
fn with_cx(strings: &Strings, list: &mut DrawList, f: impl FnOnce(&Cx)) {
    let input = Input::default();
    let mut popup = Popup::default();
    let mut painter = Painter::new(list, TEXTURES, DEFAULT);
    let cx = Cx::new(&mut painter, strings, &input, &mut popup);
    f(&cx);
}

/// What is wrong with a frame's text.
fn problems(runs: &[TextRun], size: (f32, f32)) -> Vec<String> {
    let window = Rect::new(0.0, 0.0, size.0, size.1);
    let shown = |run: &TextRun| {
        let rect = run.clip.map_or(run.rect, |clip| intersect(run.rect, clip));
        (rect.w > 0.5 && rect.h > 0.5).then_some(rect)
    };
    let mut out = Vec::new();
    for run in runs {
        let Some(rect) = shown(run) else { continue };
        if rect.x < -0.5 || rect.right() > window.w + 0.5 || rect.bottom() > window.h + 0.5 {
            out.push(format!(
                "outside the window: {:?} at {:?}",
                run.text, run.rect
            ));
        }
        if let Some(c) = run
            .text
            .chars()
            .find(|&c| c != ' ' && ascii8::rows_for(c as u32).is_none())
        {
            out.push(format!(
                "{c:?} is not in the font, drawn as '?': {:?}",
                run.text
            ));
        }
        if let Some(clip) = run.clip
            && (run.rect.x < clip.x - 0.5 || run.rect.right() > clip.right() + 0.5)
        {
            out.push(format!(
                "cut at the side: {:?} at {:?} in {:?}",
                run.text, run.rect, clip
            ));
        }
    }
    for (i, a) in runs.iter().enumerate() {
        let Some(ra) = shown(a) else { continue };
        for b in &runs[i + 1..] {
            let Some(rb) = shown(b) else { continue };
            let both = intersect(ra, rb);
            if a.layer == b.layer && both.w > 1.0 && both.h > 1.0 {
                out.push(format!(
                    "overlap: {:?} at {:?} and {:?} at {:?}",
                    a.text, a.rect, b.text, b.rect
                ));
            }
        }
    }
    out
}

fn intersect(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    Rect::new(
        x,
        y,
        (a.right().min(b.right()) - x).max(0.0),
        (a.bottom().min(b.bottom()) - y).max(0.0),
    )
}

/// The draw list in pixels, as the renderer would put it on screen.
fn rasterize(list: &DrawList, size: (f32, f32)) -> RgbaImage {
    let font = super::kit::paint::atlas();
    let (w, h) = ((size.0 as u32) * SCALE, (size.1 as u32) * SCALE);
    let bg = theme::BG.map(|c| (c * 255.0) as u8);
    let mut image = RgbaImage::from_pixel(w, h, image::Rgba(bg));
    for call in &list.calls {
        let clip = call.scissor.unwrap_or([0.0, 0.0, size.0, size.1]);
        for quad in call.first / 6..(call.first + call.count) / 6 {
            let v = &list.vertices[quad as usize * 4..quad as usize * 4 + 4];
            let ([x0, y0], [x1, y1]) = (v[0].pos, v[2].pos);
            let ([u0, v0], [u1, v1]) = (v[0].uv, v[2].uv);
            let color = v[0].color.map(|c| f32::from(c) / 255.0);
            let px = |g: f32| (g * SCALE as f32).round().max(0.0) as u32;
            let (left, right) = (px(x0.max(clip[0])), px(x1.min(clip[0] + clip[2])).min(w));
            let (top, bottom) = (px(y0.max(clip[1])), px(y1.min(clip[1] + clip[3])).min(h));
            for y in top..bottom {
                for x in left..right {
                    let gx = (x as f32 + 0.5) / SCALE as f32;
                    let gy = (y as f32 + 0.5) / SCALE as f32;
                    let texel = match call.texture {
                        TextureId(1) => {
                            let u = u0 + (gx - x0) / (x1 - x0) * (u1 - u0);
                            let t = v0 + (gy - y0) / (y1 - y0) * (v1 - v0);
                            let tx = ((u * font.width() as f32) as u32).min(font.width() - 1);
                            let ty = ((t * font.height() as f32) as u32).min(font.height() - 1);
                            font.get_pixel(tx, ty).0.map(|c| f32::from(c) / 255.0)
                        }
                        // Heads and icons: a grey stand-in.
                        _ => [0.5, 0.5, 0.5, 1.0],
                    };
                    let src: [f32; 4] = std::array::from_fn(|i| texel[i] * color[i]);
                    let dst = image.get_pixel_mut(x, y);
                    for i in 0..3 {
                        let d = f32::from(dst.0[i]) / 255.0;
                        dst.0[i] = ((src[i] * src[3] + d * (1.0 - src[3])) * 255.0).round() as u8;
                    }
                }
            }
        }
    }
    image
}

#[test]
fn no_page_cuts_or_overlaps_its_text() {
    let out = std::env::var_os("MELON_SNAPSHOTS").map(PathBuf::from);
    let mut list = DrawList::new();
    let mut found = Vec::new();
    for language in LANGUAGES {
        let strings = Strings::new(language);
        for (index, (name, setup)) in pages().into_iter().enumerate() {
            let home = Home::new(&format!("{index}"));
            let mut world = world(&home.0);
            if let Some(tab) = name.strip_prefix("settings-") {
                world.shell.settings_menu.show_tab(tab.parse().unwrap());
            }
            setup(&mut world, &strings, &mut list);
            // The controller test finds pads on a thread: give it a moment for the pictures.
            if out.is_some() && name == "settings-6" {
                for _ in 0..30 {
                    frame(&mut world, &strings, DEFAULT, &mut list);
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
            for size in [SMALLEST, DEFAULT] {
                // Two frames: some views size themselves from the one before.
                frame(&mut world, &strings, size, &mut list);
                let runs = frame(&mut world, &strings, size, &mut list);
                let tag = format!("{}-{name}-{}x{}", language.code(), size.0, size.1);
                for problem in problems(&runs, size) {
                    found.push(format!("{tag}: {problem}"));
                }
                if let Some(dir) = &out {
                    std::fs::create_dir_all(dir).unwrap();
                    rasterize(&list, size)
                        .save(dir.join(format!("{tag}.png")))
                        .unwrap();
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "{} problems:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn a_scroll_bar_follows_the_pointer_and_takes_the_press() {
    use super::kit::Scroll;
    let strings = Strings::new(LANGUAGES[0]);
    let mut list = DrawList::new();
    let mut popup = Popup::default();
    let mut scroll = Scroll::default();
    let area = Rect::new(10.0, 10.0, 100.0, 100.0);
    // 400 of content in 100: the bar is 25 high at the top, on the area's right edge.
    let mut step = |input: &Input, scroll: &mut Scroll| {
        let mut painter = Painter::new(&mut list, TEXTURES, DEFAULT);
        let mut cx = Cx::new(&mut painter, &strings, input, &mut popup);
        let top = scroll.begin(&mut cx, area, 400.0);
        let under = cx.clicked(Rect::new(area.x, area.y, area.w, 20.0));
        scroll.end(&mut cx, area, 400.0);
        (top, under)
    };
    let press = Input {
        mouse: (108.0, 15.0),
        click: Some((108.0, 15.0)),
        held: true,
        ..Input::default()
    };
    let (top, under) = step(&press, &mut scroll);
    assert_eq!(top, area.y);
    assert!(!under, "the row under the bar was pressed too");
    // Down by half the travel (75): half way through the content.
    let drag = Input {
        mouse: (40.0, 15.0 + 37.5),
        held: true,
        ..Input::default()
    };
    let (top, _) = step(&drag, &mut scroll);
    assert_eq!(top, area.y - 150.0);
    // Let go: moving no longer scrolls.
    let free = Input {
        mouse: (40.0, 100.0),
        ..Input::default()
    };
    assert_eq!(step(&free, &mut scroll).0, area.y - 150.0);
    // A press on the track below the bar jumps there.
    let jump = Input {
        mouse: (108.0, 105.0),
        click: Some((108.0, 105.0)),
        held: true,
        ..Input::default()
    };
    assert_eq!(step(&jump, &mut scroll).0, area.y - 300.0);
}

/// One frame of the main page with `input`, at the default size.
fn frame_with(world: &mut World, strings: &Strings, list: &mut DrawList, input: &Input) {
    list.clear();
    let mut popup = Popup::default();
    let mut painter = Painter::new(list, TEXTURES, DEFAULT);
    let mut cx = Cx::new(&mut painter, strings, input, &mut popup);
    let status = Status {
        busy: false,
        running: None,
        restoring: false,
        catalog_checked: true,
        heads: &world.heads,
    };
    let _ = world.shell.frame(&mut cx, &status, false);
    cx.finish();
}

#[test]
fn an_instance_is_dragged_into_a_group_and_before_another() {
    let home = Home::new("drag");
    let mut world = world(&home.0);
    let strings = Strings::new(LANGUAGES[0]);
    let mut list = DrawList::new();
    let java = world.shell.settings.instance.clone().unwrap();
    instances::set_group(&world.shell.home, &java, "Friends").unwrap();
    world.shell.settings.groups = vec!["Default".into(), "Empty".into()];
    world.shell.reload();
    // As drawn at 640x360: the loose row holds Melon latest, then Survival; "Empty" below.
    let mut drag = |world: &mut World, from: (f32, f32), to: (f32, f32)| {
        let steps = [
            Input {
                mouse: from,
                click: Some(from),
                held: true,
                ..Input::default()
            },
            Input {
                mouse: ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0),
                held: true,
                ..Input::default()
            },
            Input {
                mouse: to,
                held: true,
                ..Input::default()
            },
            Input {
                mouse: to,
                ..Input::default()
            },
        ];
        for input in &steps {
            frame_with(world, &strings, &mut list, input);
        }
    };
    let names = |world: &World| -> Vec<(String, String)> {
        super::instance_grid::sections(
            &world.shell.instances,
            &world.shell.settings.groups,
            &world.shell.settings.instance_order,
        )
        .into_iter()
        .flat_map(|(g, members)| members.into_iter().map(move |i| (i.name, g.clone())))
        .collect()
    };
    // Survival onto the left half of Melon latest: in front of it.
    drag(&mut world, (120.0, 103.0), (35.0, 103.0));
    let order = names(&world);
    assert!(order[0].0.starts_with("Survival"), "{order:?}");
    assert_eq!(order[1].0, "Melon latest");
    // Melon latest (now second) into the empty group.
    drag(&mut world, (120.0, 103.0), (100.0, 170.0));
    let melon = world
        .shell
        .instances
        .iter()
        .find(|i| i.name == "Melon latest")
        .unwrap();
    assert_eq!(melon.group.as_deref(), Some("Empty"), "{:?}", names(&world));
    // A press and let go without moving only selects.
    let before = names(&world);
    drag(&mut world, (46.0, 103.0), (46.0, 103.0));
    assert_eq!(names(&world), before);
}

#[test]
fn a_group_is_renamed_with_its_instances_and_one_always_stays() {
    let home = Home::new("groups");
    let mut world = world(&home.0);
    // Instances made before groups land in the one group there then is.
    assert_eq!(world.shell.settings.groups, ["Default"]);
    assert!(
        world
            .shell
            .instances
            .iter()
            .all(|i| i.group.as_deref() == Some("Default"))
    );
    assert!(world.shell.rename_group("Default", "Main"));
    assert_eq!(world.shell.settings.groups, ["Main"]);
    assert!(
        world
            .shell
            .instances
            .iter()
            .all(|i| i.group.as_deref() == Some("Main"))
    );
    // A taken or bad name is refused.
    world.shell.settings.groups.push("Other".into());
    assert!(!world.shell.rename_group("Main", "other"));
    assert!(!world.shell.rename_group("Main", "a/b"));
    // Edited by hand to none: Default comes back on the next start.
    std::fs::write(home.0.join("launcher.json"), r#"{"welcome":false}"#).unwrap();
    for instance in &world.shell.instances {
        instances::set_group(&home.0, &instance.id, "").unwrap();
    }
    let shell = Shell::new(&home.0);
    assert_eq!(shell.settings.groups, ["Default"]);
    assert!(
        shell
            .instances
            .iter()
            .all(|i| i.group.as_deref() == Some("Default"))
    );
}

#[test]
fn groups_are_dragged_folded_and_removed() {
    let home = Home::new("group-drag");
    let mut world = world(&home.0);
    let strings = Strings::new(LANGUAGES[0]);
    let mut list = DrawList::new();
    let java = world.shell.settings.instance.clone().unwrap();
    instances::set_group(&world.shell.home, &java, "Friends").unwrap();
    world.shell.settings.groups = vec!["Default".into(), "Empty".into()];
    world.shell.reload();
    assert_eq!(world.shell.settings.groups, ["Default", "Empty", "Friends"]);
    let mut gesture = |world: &mut World, from: (f32, f32), to: (f32, f32)| {
        let steps = [
            Input {
                mouse: from,
                click: Some(from),
                held: true,
                ..Input::default()
            },
            Input {
                mouse: to,
                held: true,
                ..Input::default()
            },
            Input {
                mouse: to,
                ..Input::default()
            },
        ];
        for input in &steps {
            frame_with(world, &strings, &mut list, input);
        }
    };
    // As drawn at 640x360: headers of Default at 75, Empty at 151, Friends at 193.
    gesture(&mut world, (60.0, 197.0), (60.0, 70.0));
    assert_eq!(world.shell.settings.groups, ["Friends", "Default", "Empty"]);
    // A press let go in place folds the group, and the next unfolds it.
    gesture(&mut world, (60.0, 79.0), (60.0, 79.0));
    assert_eq!(world.shell.settings.collapsed_groups, ["Friends"]);
    gesture(&mut world, (60.0, 79.0), (60.0, 79.0));
    assert!(world.shell.settings.collapsed_groups.is_empty());
    // Removing a group with an instance deletes the instance and its folder.
    let folder = world
        .shell
        .instances
        .iter()
        .find(|i| i.id == java)
        .unwrap()
        .path
        .clone();
    assert!(folder.is_dir());
    world.shell.remove_group("Friends");
    assert_eq!(world.shell.settings.groups, ["Default", "Empty"]);
    assert!(world.shell.instances.iter().all(|i| i.id != java));
    assert!(!folder.exists());
    assert_eq!(world.shell.instances.len(), 2);
    // The last group stays.
    world.shell.remove_group("Empty");
    world.shell.remove_group("Default");
    assert_eq!(world.shell.settings.groups, ["Default"]);
}

#[test]
fn only_loaders_and_minecraft_versions_that_go_together_are_offered() {
    use crate::loaders::Loader;
    let home = Home::new("offered");
    let mut world = world(&home.0);
    let shell = &mut world.shell;
    shell.mojang_releases = vec!["26.4.1".into(), "26.3".into()];
    shell.answer_loader_games(Loader::Quilt, &["26.3", "26.4-pre-1"]);
    for loader in [Loader::Fabric, Loader::Forge, Loader::NeoForge] {
        shell.answer_loader_games(loader, &["26.3", "26.4.1"]);
    }
    assert_eq!(
        shell.offered_loaders("26.4.1"),
        [Loader::Fabric, Loader::Forge, Loader::NeoForge]
    );
    assert_eq!(shell.offered_loaders("26.3"), Loader::ALL);
    assert_eq!(shell.java_versions_for(Some(Loader::Quilt)), ["26.3"]);
    let all = shell.java_versions_for(None);
    assert!(all.iter().any(|v| v == "26.4.1") && all.iter().any(|v| v == "26.3"));
    assert!(
        shell
            .java_versions_for(Some(Loader::NeoForge))
            .iter()
            .any(|v| v == "26.4.1")
    );
}
