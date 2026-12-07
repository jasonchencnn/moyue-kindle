// SPDX-License-Identifier: AGPL-3.0-or-later
//! Validated local theme packages with atomic per-page selection and recovery.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use aristotle_ui::geom::Screen;
use aristotle_ui::theme_render::GrayAsset;
use aristotle_ui::theme_v2::{
    self, asset_file_name, validate_theme, Anchor, Appearance, Decoration, DecorationContent,
    Layout, LibraryCard, LineStyle, Page, PageLayouts, Pages, Placement, Slot, ThemePackageV2,
};
use flate2::{Crc, Decompress, FlushDecompress, Status};
use serde::{Deserialize, Serialize};

const MAX_ARCHIVE_BYTES: u64 = 500 * 1024;
const MAX_EXPANDED_BYTES: usize = 512 * 1024;
const MAX_MEMBER_BYTES: usize = 64 * 1024;
const MAX_ENTRIES: usize = 128;
const MAX_IMAGE_PIXELS: u64 = 8 * 1024 * 1024;
const ACTIVE: &str = "active_theme";
const PENDING: &str = "pending_theme";
const STAGING: &str = "staging";
const MARKER_PART: &str = "pending_theme.part";

/// A store in an app-owned directory, locked against concurrent writers.
pub(crate) struct ThemeStore {
    root: PathBuf,
    _lock: File,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct Selection {
    pub home: Option<String>,
    pub quick_panel: Option<String>,
    pub library: Option<String>,
    pub reader: Option<String>,
}

impl Selection {
    fn both(id: &str) -> Self {
        Self {
            home: Some(id.to_owned()),
            quick_panel: Some(id.to_owned()),
            ..Self::default()
        }
    }

    pub(crate) fn page(&self, page: Page) -> &Option<String> {
        match page {
            Page::Home => &self.home,
            Page::Library => &self.library,
            Page::Reader => &self.reader,
            Page::QuickPanel => &self.quick_panel,
        }
    }

    pub(crate) fn set_page(&mut self, page: Page, id: String) {
        *match page {
            Page::Home => &mut self.home,
            Page::Library => &mut self.library,
            Page::Reader => &mut self.reader,
            Page::QuickPanel => &mut self.quick_panel,
        } = Some(id);
    }

    fn ids(&self) -> impl Iterator<Item = &str> {
        Page::ALL
            .into_iter()
            .filter_map(|page| self.page(page).as_deref())
    }
}

fn valid_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())
}

fn valid_id(id: &str) -> bool {
    matches!(id, "theme-a" | "theme-b") || valid_code(id)
}

impl ThemeStore {
    /// Opens a store. Recover an interrupted trial before applying any theme.
    pub(crate) fn open(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("theme.lock"))?;
        lock.try_lock()?;
        if let Some(parent) = root.parent() {
            let parent = if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            };
            sync_dir(parent)?;
        }
        Ok(Self {
            root: root.to_owned(),
            _lock: lock,
        })
    }

    /// The committed page selection. Wave 1 pointers select both pages.
    pub(crate) fn selection(&self) -> io::Result<Selection> {
        Ok(self.read_selection(ACTIVE)?.unwrap_or_default())
    }

    /// Lists all local packages, including those imported by Wave 1.
    pub(crate) fn packages(&self) -> io::Result<Vec<String>> {
        let mut ids = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            if let Ok(id) = entry.file_name().into_string() {
                if valid_id(&id)
                    && entry.file_type()?.is_dir()
                    && entry.path().join("theme.json").is_file()
                {
                    ids.push(id);
                }
            }
        }
        ids.sort_unstable();
        Ok(ids)
    }

    /// Reads an already installed package using its verified local identifier.
    pub(crate) fn package(&self, id: &str) -> io::Result<(ThemePackageV2, PathBuf)> {
        if !valid_id(id) {
            return Err(invalid("invalid local theme identifier"));
        }
        let dir = self.root.join(id);
        let bytes = read_limited(&dir.join("theme.json"), MAX_MEMBER_BYTES as u64)?;
        let theme = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        Ok((theme, dir))
    }

    /// Saves an immutable public work after validation and off-screen preflight.
    pub(crate) fn install(
        &self,
        code: &str,
        bytes: &[u8],
        screen: Screen,
        preflight: impl FnOnce(&ThemePackageV2, &Path) -> io::Result<()>,
    ) -> io::Result<()> {
        if !valid_code(code) {
            return Err(invalid("invalid theme work code"));
        }
        let dir = self.root.join(code);
        if dir.exists() {
            let (theme, dir) = self.package(code)?;
            validate_theme(&theme, screen).map_err(io::Error::other)?;
            return preflight(&theme, &dir);
        }
        self.stage(bytes, &dir, screen, preflight)
    }

    fn stage(
        &self,
        bytes: &[u8],
        dest: &Path,
        screen: Screen,
        preflight: impl FnOnce(&ThemePackageV2, &Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let staging = self.root.join(STAGING);
        ignore_missing(fs::remove_dir_all(&staging))?;
        fs::create_dir(&staging)?;
        let result = (|| {
            let theme = unpack(bytes, &staging, screen)?;
            preflight(&theme, &staging)?;
            #[cfg(test)]
            ignore_missing(fs::remove_dir_all(dest))?;
            fs::rename(&staging, dest)?;
            sync_dir(&self.root)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        result
    }

    #[cfg(test)]
    fn active_dir(&self) -> io::Result<Option<PathBuf>> {
        let selection = self
            .read_selection(PENDING)?
            .map_or_else(|| self.selection(), Ok)?;
        Ok(selection.home.map(|id| self.root.join(id)))
    }

    #[cfg(test)]
    fn begin_trial(
        &self,
        archive: &Path,
        current: Screen,
        preflight: impl FnOnce(&ThemePackageV2, &Path) -> io::Result<()>,
    ) -> io::Result<PathBuf> {
        if self.root.join(PENDING).exists() {
            return Err(io::Error::other("a theme trial is already pending"));
        }
        let bytes = read_limited(archive, MAX_ARCHIVE_BYTES)?;
        let id = if self.selection()?.home.as_deref() == Some("theme-a") {
            "theme-b"
        } else {
            "theme-a"
        };
        let dir = self.root.join(id);
        self.stage(&bytes, &dir, current, preflight)?;
        self.begin_selection(&Selection::both(id))?;
        Ok(dir)
    }

    /// Commits the trial after the first screen has rendered successfully.
    /// One rename replaces the old active pointer and clears the dirty marker.
    pub(crate) fn commit_trial(&self) -> io::Result<bool> {
        if self.read_selection(PENDING)?.is_none() {
            return Ok(false);
        }
        fs::rename(self.root.join(PENDING), self.root.join(ACTIVE))?;
        sync_dir(&self.root)?;
        Ok(true)
    }

    /// Drops any interrupted trial, leaving the previously committed pointer
    /// in place. Safe to call again on the next startup.
    pub(crate) fn recover_if_dirty(&self) -> io::Result<bool> {
        match fs::remove_file(self.root.join(PENDING)) {
            Ok(()) => {
                sync_dir(&self.root)?;
                Ok(true)
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(err),
        }
    }

    /// Publishes a selection after the caller has validated and pre-rendered it.
    pub(crate) fn begin_selection(&self, selection: &Selection) -> io::Result<()> {
        if self.read_selection(PENDING)?.is_some() {
            return Err(io::Error::other("a theme trial is already pending"));
        }
        for id in selection.ids() {
            if !valid_id(id) || !self.root.join(id).join("theme.json").is_file() {
                return Err(invalid("selected theme package is missing"));
            }
        }
        let bytes = serde_json::to_vec(selection).map_err(io::Error::other)?;
        let part = self.root.join(MARKER_PART);
        ignore_missing(fs::remove_file(&part))?;
        write_new(&part, &bytes)?;
        let pending = self.root.join(PENDING);
        fs::rename(&part, &pending)?;
        if let Err(error) = sync_dir(&self.root) {
            let _ = fs::remove_file(pending);
            return Err(error);
        }
        Ok(())
    }

    fn read_selection(&self, marker: &str) -> io::Result<Option<Selection>> {
        let bytes = match read_limited(&self.root.join(marker), 128) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        let selection = match bytes.as_slice() {
            b"theme-a" => Selection::both("theme-a"),
            b"theme-b" => Selection::both("theme-b"),
            _ => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
        };
        if selection.ids().any(|id| !valid_id(id)) {
            return Err(invalid("invalid theme store pointer"));
        }
        Ok(Some(selection))
    }
}

/// Loads an immutable package by public work code through the app's HTTP policy.
pub(crate) fn fetch(data: &Path, code: &str) -> io::Result<Vec<u8>> {
    let base = match std::env::var("ARISTOTLE_THEME_SERVICE_URL") {
        Ok(url) => url,
        Err(_) => match read_limited(&data.join("theme-service-url"), 2048) {
            Ok(bytes) => String::from_utf8(bytes).map_err(io::Error::other)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                option_env!("ARISTOTLE_THEME_SERVICE_URL")
                    .map(str::to_owned)
                    .ok_or_else(|| io::Error::other("theme-service-url is not configured"))?
            }
            Err(error) => return Err(error),
        },
    };
    fetch_from(&crate::net::Net::policy(), &base, code)
}

fn fetch_from(
    policy: &aristotle_net::policy::Policy,
    base: &str,
    code: &str,
) -> io::Result<Vec<u8>> {
    if !valid_code(code) {
        return Err(invalid("invalid public theme work code"));
    }
    let base = aristotle_net::url::Url::parse(base).map_err(io::Error::other)?;
    if base.target() != "/" {
        return Err(invalid("theme service URL must be an origin"));
    }
    let url = base
        .join(&format!("/api/v1/themes/{code}/package"))
        .map_err(io::Error::other)?;
    aristotle_net::policy::fetch_theme_package(policy, url, MAX_ARCHIVE_BYTES)
        .map_err(io::Error::other)
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn ignore_missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn sync_dir(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

fn read_limited(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("theme file exceeds its size limit"));
    }
    Ok(bytes)
}

fn unpack(bytes: &[u8], dir: &Path, current: Screen) -> io::Result<ThemePackageV2> {
    if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err(invalid("theme package exceeds the transport size limit"));
    }
    let members = if bytes.starts_with(b"PK") {
        zip_members(bytes)?
    } else {
        Vec::new()
    };
    let manifest = if bytes.starts_with(b"PK") {
        members
            .iter()
            .find(|m| m.name == "theme.json")
            .ok_or_else(|| invalid("theme ZIP is missing theme.json"))?
            .extract(bytes)?
    } else {
        bytes.to_vec()
    };
    let mut assets = Vec::new();
    let (theme, manifest, wire) = match serde_json::from_slice::<ThemePackageV2>(&manifest) {
        Ok(theme) => (theme, manifest, false),
        Err(_) => {
            let theme = parse_wire(&manifest, &mut assets)?;
            let manifest = serde_json::to_vec(&theme).map_err(io::Error::other)?;
            (theme, manifest, true)
        }
    };
    validate_theme(&theme, current).map_err(io::Error::other)?;

    for member in &members {
        if member.name == "theme.json" {
            continue;
        }
        let name = if wire {
            member
                .name
                .strip_prefix("images/")
                .or_else(|| asset_file_name(member.name))
        } else {
            asset_file_name(member.name)
        }
        .ok_or_else(|| invalid("invalid theme PNG path"))?;
        assets.push((format!("assets/{name}"), member.extract(bytes)?));
    }
    let expanded = assets.iter().map(|(_, data)| data.len()).sum::<usize>() + manifest.len();
    if manifest.len() > MAX_MEMBER_BYTES
        || expanded > MAX_EXPANDED_BYTES
        || assets.len() >= MAX_ENTRIES
    {
        return Err(invalid("theme exceeds the unpacked size limit"));
    }
    let mut pixels = MAX_IMAGE_PIXELS;
    let mut names = HashSet::new();
    if !assets.is_empty() {
        fs::create_dir(dir.join("assets"))?;
    }
    for (path, data) in assets {
        if data.len() > MAX_MEMBER_BYTES || !names.insert(path.to_ascii_lowercase()) {
            return Err(invalid("duplicate or oversized theme PNG"));
        }
        validate_png(&data, &mut pixels)?;
        write_new(&dir.join(path), &data)?;
    }
    for path in theme.asset_paths() {
        if !dir.join(path).is_file() {
            return Err(invalid("theme references a missing PNG asset"));
        }
    }
    if !names.is_empty() {
        sync_dir(&dir.join("assets"))?;
    }
    write_new(&dir.join("theme.json"), &manifest)?;
    sync_dir(dir)?;
    Ok(theme)
}

#[derive(Deserialize)]
struct WirePackage {
    schema_version: u32,
    tokens: WireStyle,
    pages: WirePages,
}

#[derive(Deserialize)]
struct WirePages {
    home: Option<WireLayout>,
    library: Option<WireLayout>,
    reader: Option<WireLayout>,
    quick_panel: Option<WireLayout>,
}

#[derive(Deserialize)]
struct WireLayout {
    underlay: Vec<WireElement>,
    slots: Vec<WireElement>,
    overlay: Vec<WireElement>,
    #[serde(alias = "card_template")]
    card: Option<LibraryCard>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum WireAnchor {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    Center,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

#[derive(Default, Deserialize)]
struct WireStyle {
    ink: Option<u8>,
    paper: Option<u8>,
    corner_style: Option<theme_v2::CornerStyle>,
    line_width: Option<f64>,
    radius: Option<f64>,
    font_size: Option<f64>,
    line_style: Option<String>,
}

impl WireStyle {
    fn appearance(self) -> Appearance {
        let number = |n: f64| n.round() as u16;
        Appearance {
            gray: self.ink,
            fill_gray: self.paper,
            corner_style: self.corner_style,
            stroke_width: self.line_width.map(number),
            corner_radius: self.radius.map(number),
            font_size: self.font_size.map(number),
            line_style: self.line_style.as_deref().map(|style| match style {
                "dashed" => LineStyle::Dashed,
                "dotted" => LineStyle::Dotted,
                "double" => LineStyle::Double,
                "hand" => LineStyle::HandDrawn,
                _ => LineStyle::Solid,
            }),
        }
    }
}

#[derive(Deserialize)]
struct WireElement {
    kind: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    w_mm: Option<f64>,
    h_mm: Option<f64>,
    anchor: Option<WireAnchor>,
    action: Option<String>,
    text: Option<String>,
    d: Option<String>,
    src: Option<String>,
    #[serde(default)]
    hidden: bool,
    scale: Option<f64>,
    #[serde(default)]
    z: i32,
    #[serde(flatten)]
    style: WireStyle,
}

impl WireElement {
    fn placement(&self) -> io::Result<Placement> {
        if !(self.x >= 0.0
            && self.y >= 0.0
            && self.w > 0.0
            && self.h > 0.0
            && self.x + self.w <= 1000.000001
            && self.y + self.h <= 1000.000001)
            || self.w_mm.is_some_and(|v| !(0.1..=300.0).contains(&v))
            || self.h_mm.is_some_and(|v| !(0.1..=300.0).contains(&v))
        {
            return Err(invalid("invalid service theme placement"));
        }
        // The service stores a top-left bounding box on the 600×800 / 167
        // DPI reference screen. Recover the chosen anchor within that box.
        let (anchor, fx, fy) = match self.anchor.as_ref().unwrap_or(&WireAnchor::TopLeft) {
            WireAnchor::TopLeft => (Anchor::TopLeft, 0.0, 0.0),
            WireAnchor::TopCenter => (Anchor::Top, 0.5, 0.0),
            WireAnchor::TopRight => (Anchor::TopRight, 1.0, 0.0),
            WireAnchor::MiddleLeft => (Anchor::Left, 0.0, 0.5),
            WireAnchor::Center => (Anchor::Center, 0.5, 0.5),
            WireAnchor::MiddleRight => (Anchor::Right, 1.0, 0.5),
            WireAnchor::BottomLeft => (Anchor::BottomLeft, 0.0, 1.0),
            WireAnchor::BottomCenter => (Anchor::Bottom, 0.5, 1.0),
            WireAnchor::BottomRight => (Anchor::BottomRight, 1.0, 1.0),
        };
        Ok(Placement {
            anchor,
            x: (self.x + self.w * fx).round() as u16,
            y: (self.y + self.h * fy).round() as u16,
            width: self
                .w_mm
                .map_or(self.w * 0.6 * 300.0 / 167.0, |mm| mm * 300.0 / 25.4)
                .round() as u16,
            height: self
                .h_mm
                .map_or(self.h * 0.8 * 300.0 / 167.0, |mm| mm * 300.0 / 25.4)
                .round() as u16,
        })
    }
}

fn wire_action(page: theme_v2::Page, name: &str) -> io::Result<u32> {
    use aristotle_ui::{
        nav,
        screens::{home, library, quick_panel, reader},
    };
    use quick_panel::action::*;
    let id = if page == theme_v2::Page::Home {
        match name {
            "home.resume" | "home.open_reader" => home::action::RESUME,
            "home.all_books" | "home.open_library" => home::action::ALL_BOOKS,
            "home.recent" => home::action::RECENT,
            "home.next_quote" => home::action::NEXT_QUOTE,
            "system.settings" | "system.restore_default" => nav::action::TAB + 2,
            _ => return Err(invalid("unknown home action in theme package")),
        }
    } else if page == Page::Library {
        use library::action as a;
        match name {
            "library.resume" => a::RESUME,
            "library.search" => a::SEARCH,
            "library.sort" => a::SORT,
            "library.prev_page" => a::PREV_PAGE,
            "library.next_page" => a::NEXT_PAGE,
            "library.jump" => a::JUMP,
            "library.back" => a::BACK,
            "library.toggle_layout" => a::TOGGLE_LAYOUT,
            "library.filter" => a::FILTER,
            "library.view" => a::VIEW,
            "library.wifi_transfer" => a::WIFI_TRANSFER,
            "library.cloud_library" => a::CLOUD_LIBRARY,
            "library.scan" => a::SCAN,
            "library.shelf_create" => a::SHELF_CREATE,
            "library.shelf_manage" => a::SHELF_MANAGE_BOOKS,
            "library.settings" => nav::action::TAB + 2,
            _ => return Err(invalid("unknown library action in theme package")),
        }
    } else if page == Page::Reader {
        use reader::action as a;
        match name {
            "reader.back" => a::BACK,
            "reader.contents" => a::CONTENTS,
            "reader.bookmark" => a::BOOKMARK,
            "reader.prev_chapter" => a::PREV_CHAPTER,
            "reader.next_chapter" => a::NEXT_CHAPTER,
            "reader.typeset" => a::TYPESET,
            "reader.search" => a::SEARCH,
            "reader.marks" => a::MARKS,
            "reader.goto" => a::GOTO,
            "reader.menu" => a::MENU,
            "reader.bars" => a::BARS,
            "reader.tts_toggle" => a::TTS_TOGGLE,
            "reader.light" => a::LIGHT,
            "reader.font" => a::FONT_LIST,
            "reader.size_down" => a::SIZE_DOWN,
            "reader.size_up" => a::SIZE_UP,
            "reader.spacing" => a::SPACING,
            "reader.margins" => a::MARGINS,
            "reader.light_down" => a::LIGHT_DOWN,
            "reader.light_up" => a::LIGHT_UP,
            "reader.light_set" => a::LIGHT_SET,
            "reader.night" => a::NIGHT,
            "reader.pull_sync" => a::PULL_SYNC,
            "reader.push_sync" => a::PUSH_SYNC,
            _ => return Err(invalid("unknown reader action in theme package")),
        }
    } else {
        match name.strip_prefix("quick_panel.") {
            Some("frontlight") => FRONTLIGHT,
            Some("auto_brightness") => AUTO_BRIGHTNESS,
            Some("brightness_set") => BRIGHTNESS_SET,
            Some("brightness_down") => BRIGHTNESS_DOWN,
            Some("brightness_up") => BRIGHTNESS_UP,
            Some("wifi") => WIFI,
            Some("airplane") => AIRPLANE,
            Some("bluetooth") => BLUETOOTH,
            Some("sleep") => SLEEP,
            Some("reboot") => REBOOT,
            Some("reboot_confirm") => REBOOT_CONFIRM,
            Some("reboot_cancel") => REBOOT_CANCEL,
            Some("poweroff") => POWEROFF,
            Some("poweroff_confirm") => POWEROFF_CONFIRM,
            Some("poweroff_cancel") => POWEROFF_CANCEL,
            Some("rotate") => ROTATE,
            Some("close") => CLOSE,
            Some("dismiss") => DISMISS,
            _ => return Err(invalid("unknown quick-panel action in theme package")),
        }
    };
    Ok(id)
}

type Assets = Vec<(String, Vec<u8>)>;

fn parse_wire(bytes: &[u8], assets: &mut Assets) -> io::Result<ThemePackageV2> {
    let wire: WirePackage = serde_json::from_slice(bytes).map_err(io::Error::other)?;
    let mut page = |page, layout: WireLayout| -> io::Result<PageLayouts> {
        let mut slots = Vec::new();
        for item in layout.slots {
            let action = wire_action(page, item.action.as_deref().unwrap_or_default())?;
            let locked =
                page == theme_v2::Page::QuickPanel && theme_v2::is_locked_quick_action(action);
            if locked && (item.hidden || item.scale.is_some_and(|scale| scale != 1.0)) {
                return Err(invalid("service theme modifies a protected action"));
            }
            slots.push(Slot {
                action,
                placement: if locked || item.hidden {
                    None
                } else {
                    Some(item.placement()?)
                },
                hidden: item.hidden,
                label: if locked { None } else { item.text },
                svg_path: if locked { None } else { item.d },
                style: if locked {
                    Appearance::default()
                } else {
                    item.style.appearance()
                },
            });
        }
        let mut layer = |mut input: Vec<WireElement>| -> io::Result<Vec<Decoration>> {
            input.sort_by_key(|item| item.z);
            input
                .into_iter()
                .filter(|item| !item.hidden)
                .map(|item| {
                    let placement = item.placement()?;
                    let action = item
                        .action
                        .as_deref()
                        .map(|name| wire_action(page, name))
                        .transpose()?;
                    let content = match item.kind.as_str() {
                        "line" => DecorationContent::Line,
                        "rect" => DecorationContent::Frame,
                        "text" => DecorationContent::Text {
                            text: item.text.unwrap_or_default(),
                        },
                        "svg" | "signature" => DecorationContent::Svg {
                            path: item.d.unwrap_or_default(),
                        },
                        "image" => DecorationContent::Image {
                            asset: wire_asset(item.src.as_deref().unwrap_or_default(), assets)?,
                        },
                        _ => return Err(invalid("unsupported service theme decoration")),
                    };
                    Ok(Decoration {
                        placement,
                        content,
                        action,
                        style: item.style.appearance(),
                    })
                })
                .collect()
        };
        let underlay = layer(layout.underlay)?;
        let overlay = layer(layout.overlay)?;
        Ok(PageLayouts {
            portrait: Layout {
                underlay,
                slots,
                overlay,
                card: layout.card,
                ..Layout::default()
            },
            landscape: None,
        })
    };
    Ok(ThemePackageV2 {
        schema_version: wire.schema_version,
        tokens: wire.tokens.appearance(),
        pages: Pages {
            home: wire
                .pages
                .home
                .map(|layout| page(theme_v2::Page::Home, layout))
                .transpose()?,
            library: wire
                .pages
                .library
                .map(|layout| page(Page::Library, layout))
                .transpose()?,
            reader: wire
                .pages
                .reader
                .map(|layout| page(Page::Reader, layout))
                .transpose()?,
            quick_panel: wire
                .pages
                .quick_panel
                .map(|layout| page(theme_v2::Page::QuickPanel, layout))
                .transpose()?,
        },
    })
}

fn valid_image_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".png") else {
        return false;
    };
    !stem.is_empty()
        && stem.len() <= 96
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn wire_asset(src: &str, assets: &mut Assets) -> io::Result<String> {
    if let Some(name) = src
        .strip_prefix("images/")
        .filter(|name| valid_image_name(name))
    {
        return Ok(format!("assets/{name}"));
    }
    let encoded = src
        .strip_prefix("data:image/png;base64,")
        .ok_or_else(|| invalid("theme images must be package PNGs"))?;
    let data = decode_base64(encoded)?;
    let name = format!("assets/inline-{}.png", assets.len());
    assets.push((name.clone(), data));
    Ok(name)
}

fn decode_base64(encoded: &str) -> io::Result<Vec<u8>> {
    let encoded = encoded.trim_end_matches('=');
    if encoded.len() > (MAX_MEMBER_BYTES * 4).div_ceil(3) || encoded.len() % 4 == 1 {
        return Err(invalid("invalid base64 PNG size"));
    }
    let mut data = Vec::with_capacity(encoded.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for b in encoded.bytes() {
        let sextet = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(invalid("invalid base64 PNG")),
        };
        acc = (acc << 6) | u32::from(sextet);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            data.push((acc >> bits) as u8);
        }
    }
    Ok(data)
}

/// Decodes a bounded PNG for the UI, preserving alpha and 16-level gray.
pub(crate) fn load_asset(dir: &Path, path: &str) -> io::Result<GrayAsset> {
    if asset_file_name(path).is_none() {
        return Err(invalid("invalid theme PNG path"));
    }
    let data = read_limited(&dir.join(path), MAX_MEMBER_BYTES as u64)?;
    let mut decoder =
        png::Decoder::new_with_limits(Cursor::new(data), png::Limits { bytes: 1024 * 1024 });
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(io::Error::other)?;
    let info = reader.info();
    if info.width > 4096
        || info.height > 4096
        || info.animation_control.is_some()
        || u64::from(info.width) * u64::from(info.height) > MAX_IMAGE_PIXELS
    {
        return Err(invalid("PNG dimensions or animation are unsupported"));
    }
    let mut decoded = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or_else(|| invalid("invalid PNG buffer size"))?
    ];
    let frame = reader.next_frame(&mut decoded).map_err(io::Error::other)?;
    reader.finish().map_err(io::Error::other)?;
    fn luma(p: &[u8]) -> u8 {
        ((77 * u16::from(p[0]) + 150 * u16::from(p[1]) + 29 * u16::from(p[2]) + 128) >> 8) as u8
    }
    let (channels, convert): (usize, fn(&[u8]) -> [u8; 2]) = match frame.color_type {
        png::ColorType::Grayscale => (1, |p| [p[0], 255]),
        png::ColorType::GrayscaleAlpha => (2, |p| [p[0], p[1]]),
        png::ColorType::Rgb => (3, |p| [luma(p), 255]),
        png::ColorType::Rgba => (4, |p| [luma(p), p[3]]),
        png::ColorType::Indexed => return Err(invalid("unsupported PNG palette")),
    };
    let pixels = decoded[..frame.buffer_size()]
        .chunks_exact(channels)
        .map(|p| {
            let [gray, alpha] = convert(p);
            [((u16::from(gray) + 8) / 17 * 17) as u8, alpha]
        })
        .collect();
    Ok(GrayAsset {
        width: frame.width,
        height: frame.height,
        pixels,
    })
}

fn validate_png(data: &[u8], pixels_left: &mut u64) -> io::Result<()> {
    let mut decoder =
        png::Decoder::new_with_limits(Cursor::new(data), png::Limits { bytes: 1024 * 1024 });
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder.read_info().map_err(io::Error::other)?;
    let info = reader.info();
    if info.width > 4096 || info.height > 4096 || info.animation_control.is_some() {
        return Err(invalid("PNG dimensions or animation are unsupported"));
    }
    *pixels_left = pixels_left
        .checked_sub(u64::from(info.width) * u64::from(info.height))
        .ok_or_else(|| invalid("theme PNGs exceed the total pixel limit"))?;
    while reader.next_row().map_err(io::Error::other)?.is_some() {}
    reader.finish().map_err(io::Error::other)
}

struct Member<'a> {
    name: &'a str,
    data: Range<usize>,
    size: usize,
    crc: u32,
    method: u16,
}

impl Member<'_> {
    fn extract(&self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        let data = &bytes[self.data.clone()];
        let output = if self.method == 0 {
            if data.len() != self.size {
                return Err(invalid("stored ZIP member has inconsistent sizes"));
            }
            data.to_vec()
        } else {
            let mut decoder = Decompress::new(false);
            let mut output = vec![0; self.size + 1];
            let status = decoder.decompress(data, &mut output, FlushDecompress::Finish)?;
            if status != Status::StreamEnd || decoder.total_in() != data.len() as u64 {
                return Err(invalid("invalid deflated ZIP member length"));
            }
            output.truncate(decoder.total_out() as usize);
            output
        };
        let mut crc = Crc::new();
        crc.update(&output);
        if output.len() != self.size || crc.sum() != self.crc {
            return Err(invalid("ZIP member size or CRC mismatch"));
        }
        Ok(output)
    }
}

// Small, single-disk, stored/deflated ZIP profile. The library's EPUB reader
// hides local filenames and bounds inflation to its much larger EPUB limit.
fn zip_members(bytes: &[u8]) -> io::Result<Vec<Member<'_>>> {
    let end_at = (bytes.len().saturating_sub(22 + 65_535)..bytes.len().saturating_sub(21))
        .rev()
        .find(|&i| {
            let end = &bytes[i..];
            end.starts_with(b"PK\x05\x06") && end.len() == 22 + word(end, 20)
        })
        .ok_or_else(|| invalid("ZIP end record is missing"))?;
    let end = &bytes[end_at..];
    let count = word(end, 10);
    let offset = dword(end, 16) as usize;
    if end[4..8] != [0; 4]
        || word(end, 8) != count
        || !(1..=MAX_ENTRIES).contains(&count)
        || offset.checked_add(dword(end, 12) as usize) != Some(end_at)
    {
        return Err(invalid("unsupported ZIP directory"));
    }
    let mut central = &bytes[offset..end_at];
    let mut entries = Vec::with_capacity(count);
    let mut locals = Vec::with_capacity(count);
    let mut names = HashSet::new();
    let mut remaining = MAX_EXPANDED_BYTES;
    for _ in 0..count {
        let header = consume(&mut central, 46)?;
        let flags = word(header, 8);
        let method = word(header, 10) as u16;
        let size = dword(header, 24) as usize;
        let mode = word(header, 40) & 0xf000;
        if !header.starts_with(b"PK\x01\x02")
            || word(header, 34) != 0
            || flags & !0x080e != 0
            || !matches!(method, 0 | 8)
            || (header[5] == 3 && !matches!(mode, 0 | 0x8000))
            || header[38] & 0x10 != 0
            || size > MAX_MEMBER_BYTES
            || size > remaining
        {
            return Err(invalid("unsupported ZIP member or expansion size"));
        }
        remaining -= size;
        let name = std::str::from_utf8(consume(&mut central, word(header, 28))?)
            .map_err(io::Error::other)?;
        if (name != "theme.json"
            && asset_file_name(name).is_none()
            && name
                .strip_prefix("images/")
                .is_none_or(|name| !valid_image_name(name)))
            || !names.insert(name.to_ascii_lowercase())
        {
            return Err(invalid("unexpected or duplicate ZIP member name"));
        }
        consume(&mut central, word(header, 30) + word(header, 32))?;

        let start = dword(header, 42) as usize;
        let mut local = bytes[..offset]
            .get(start..)
            .ok_or_else(|| invalid("ZIP local header is outside its data area"))?;
        let local_header = consume(&mut local, 30)?;
        if !local_header.starts_with(b"PK\x03\x04")
            || local_header[6..10] != header[8..12]
            || consume(&mut local, word(local_header, 26))? != name.as_bytes()
        {
            return Err(invalid("ZIP local header disagrees with the directory"));
        }
        consume(&mut local, word(local_header, 28))?;
        let data_start = offset - local.len();
        consume(&mut local, dword(header, 20) as usize)?;
        let data_end = offset - local.len();
        if flags & 8 != 0 {
            if local.starts_with(b"PK\x07\x08") && local.get(4..16) == Some(&header[16..28]) {
                consume(&mut local, 4)?;
            }
            if consume(&mut local, 12)? != &header[16..28] {
                return Err(invalid("invalid ZIP data descriptor"));
            }
        } else if local_header[14..26] != header[16..28] {
            return Err(invalid(
                "ZIP local sizes or CRC disagree with the directory",
            ));
        }
        locals.push(start..offset - local.len());
        entries.push(Member {
            name,
            data: data_start..data_end,
            size,
            crc: dword(header, 16),
            method,
        });
    }
    locals.sort_unstable_by_key(|range| range.start);
    let mut end = 0;
    for range in locals {
        if range.start != end {
            return Err(invalid("ZIP local entries overlap or leave unlisted data"));
        }
        end = range.end;
    }
    if end != offset || !central.is_empty() {
        return Err(invalid("unlisted ZIP records"));
    }
    Ok(entries)
}

fn consume<'a>(bytes: &mut &'a [u8], len: usize) -> io::Result<&'a [u8]> {
    let (head, tail) = bytes
        .split_at_checked(len)
        .ok_or_else(|| invalid("truncated ZIP record"))?;
    *bytes = tail;
    Ok(head)
}

fn word(bytes: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

fn dword(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    const HOME: &[u8] = br#"{
        "schema_version": 2,
        "pages": { "home": { "portrait": {
            "slots": [{ "action": 2, "placement": {
                "anchor": "center", "x": 500, "y": 500, "width": 106, "height": 106
            }}]
        } } }
    }"#;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "aristotle-theme-store-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn archive(&self, bytes: &[u8]) -> PathBuf {
            let archive = self.0.join("theme.zip");
            fs::write(&archive, bytes).unwrap();
            archive
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn zip(entries: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(method);
        for &(name, data) in entries {
            writer.start_file(name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn current() -> Screen {
        Screen::new(1072, 1448, 300).unwrap()
    }

    #[test]
    fn staged_package_commits_and_interrupted_trials_restore_previous_slot() {
        let dir = TestDir::new();
        let archive = dir.archive(&zip(&[("theme.json", HOME)], CompressionMethod::Deflated));
        let root = dir.0.join("themes");
        let store = ThemeStore::open(&root).unwrap();
        assert!(ThemeStore::open(&root).is_err());
        assert_eq!(store.active_dir().unwrap(), None);
        let first = store
            .begin_trial(&archive, current(), |theme, staging| {
                assert_eq!(theme.schema_version, 2);
                assert_eq!(fs::read(staging.join("theme.json"))?, HOME);
                assert!(!root.join(PENDING).exists());
                Ok(())
            })
            .unwrap();
        assert_eq!(store.active_dir().unwrap(), Some(first));
        drop(store);

        let store = ThemeStore::open(&root).unwrap();
        assert!(store.recover_if_dirty().unwrap());
        assert!(!store.recover_if_dirty().unwrap());
        assert_eq!(store.active_dir().unwrap(), None);
        let first = store
            .begin_trial(&archive, current(), |_, _| Ok(()))
            .unwrap();
        assert!(store.commit_trial().unwrap());
        assert!(!store.commit_trial().unwrap());
        let second = store
            .begin_trial(&archive, current(), |_, _| Ok(()))
            .unwrap();
        assert_ne!(first, second);
        assert!(store
            .begin_trial(&archive, current(), |_, _| Ok(()))
            .is_err());
        drop(store);

        let store = ThemeStore::open(&root).unwrap();
        assert!(store.recover_if_dirty().unwrap());
        assert_eq!(store.active_dir().unwrap(), Some(first));
        assert!(!root.join(PENDING).exists());
        let second = store
            .begin_trial(&archive, current(), |_, _| Ok(()))
            .unwrap();
        assert!(store.commit_trial().unwrap());
        drop(store);

        let store = ThemeStore::open(&root).unwrap();
        assert!(!store.recover_if_dirty().unwrap());
        assert_eq!(store.active_dir().unwrap(), Some(second));
    }

    #[test]
    fn service_card_templates_and_reader_actions_survive_installation() {
        let dir = TestDir::new();
        let store = ThemeStore::open(&dir.0.join("themes")).unwrap();
        for card_key in ["card", "card_template"] {
            let mut pages = serde_json::json!({
                "library": { "underlay": [], "slots": [], "overlay": [] },
                "reader": { "underlay": [], "overlay": [], "slots": [
                    { "kind": "rect", "action": "reader.font", "x": 200, "y": 900,
                      "w": 180, "h": 85, "text": "Fonts" }
                ] }
            });
            pages["library"][card_key] = serde_json::json!({
                "layout": "list", "columns": "list", "frame_style": "instant", "frame": "polaroid",
                "gap": 12.5, "style": {"stroke_width": 2.5, "corner_style": "chamfer"}
            });
            let bytes = serde_json::to_vec(&serde_json::json!({
                "schema_version": 2, "tokens": {}, "pages": pages
            }))
            .unwrap();
            let id = if card_key == "card" {
                "010001"
            } else {
                "010002"
            };
            store.install(id, &bytes, current(), |_, _| Ok(())).unwrap();
            let (package, _) = store.package(id).unwrap();
            let card = package.pages.library.unwrap().portrait.card.unwrap();
            assert_eq!(card.columns(), 1);
            assert_eq!(card.frame(), theme_v2::CoverFrame::Polaroid);
            assert_eq!(card.style.stroke_width, Some(3));
            assert_eq!(
                package.pages.reader.unwrap().portrait.slots[0].action,
                aristotle_ui::screens::reader::action::FONT_LIST,
            );
        }
    }

    #[test]
    fn offline_mixed_selection_survives_restart_and_interrupted_reset() {
        let dir = TestDir::new();
        let root = dir.0.join("themes");
        let store = ThemeStore::open(&root).unwrap();
        for code in ["020202", "000001"] {
            store.install(code, HOME, current(), |_, _| Ok(())).unwrap();
        }
        assert_eq!(store.packages().unwrap(), ["000001", "020202"]);
        assert_eq!(store.selection().unwrap(), Selection::default());

        fs::write(
            root.join(ACTIVE),
            br#"{"home":"000001","quick_panel":"020202"}"#,
        )
        .unwrap();
        let old = store.selection().unwrap();
        assert_eq!(old.home.as_deref(), Some("000001"));
        assert_eq!(old.quick_panel.as_deref(), Some("020202"));
        assert!(old.library.is_none() && old.reader.is_none());
        store.begin_selection(&Selection::default()).unwrap();
        store.commit_trial().unwrap();

        let mixed = Selection {
            home: Some("000001".into()),
            quick_panel: Some("020202".into()),
            library: Some("020202".into()),
            reader: Some("000001".into()),
        };
        store.begin_selection(&mixed).unwrap();
        assert_eq!(store.selection().unwrap(), Selection::default());
        store.commit_trial().unwrap();
        store.begin_selection(&Selection::default()).unwrap();
        drop(store);

        let store = ThemeStore::open(&root).unwrap();
        assert!(store.recover_if_dirty().unwrap());
        assert_eq!(store.selection().unwrap(), mixed);
        store.begin_selection(&Selection::default()).unwrap();
        store.commit_trial().unwrap();
        assert_eq!(store.selection().unwrap(), Selection::default());
        assert_eq!(store.packages().unwrap(), ["000001", "020202"]);
        assert!(store
            .begin_selection(&Selection::both("../020202"))
            .is_err());
    }

    #[test]
    fn service_payload_resolves_flat_geometry_and_inline_png() {
        let dir = TestDir::new();
        let store = ThemeStore::open(&dir.0).unwrap();
        let service = serde_json::json!({
            "schema_version": 2, "meta": {"name": "Test"}, "tokens": {"ink": 8},
            "pages": {"home": {
                "underlay": [{"kind": "image", "x": 100, "y": 100, "w": 200, "h": 120,
                    "src": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR4nGNwaQAAAQsAxXsofu8AAAAASUVORK5CYII="}],
                "slots": [{"kind": "slot", "action": "home.all_books", "text": "Library",
                    "x": 100, "y": 650, "w": 200, "h": 100, "anchor": "bottom-left",
                    "w_mm": 18.0, "h_mm": 12.0}],
                "overlay": []
            }}
        });
        let bytes = serde_json::to_vec(&service).unwrap();
        store
            .install("003417", &bytes, current(), |package, staged| {
                let home = package.pages.home.as_ref().unwrap();
                assert_eq!(
                    home.portrait.slots[0].action,
                    aristotle_ui::screens::home::action::ALL_BOOKS
                );
                assert_eq!(home.portrait.slots[0].placement.unwrap().y, 750);
                let image = load_asset(staged, "assets/inline-0.png")?;
                assert_eq!((image.width, image.height), (1, 1));
                assert_eq!(image.pixels, [[68, 128]]);
                Ok(())
            })
            .unwrap();
        assert_eq!(store.packages().unwrap(), ["003417"]);
    }

    #[test]
    fn fetch_rejects_invalid_codes_and_unapproved_origins_before_io() {
        let policy = aristotle_net::policy::Policy {
            scoped: true,
            allowed: Vec::new(),
        };
        assert!(fetch_from(&policy, "https://themes.example.org", "123-456").is_err());
        assert!(fetch_from(&policy, "https://themes.example.org", "000003")
            .unwrap_err()
            .to_string()
            .contains("not in the allowed"));
    }

    #[test]
    fn rejects_bad_paths_and_inconsistent_headers_before_writing() {
        let dir = TestDir::new();
        let root = dir.0.join("themes");
        let store = ThemeStore::open(&root).unwrap();
        for name in [
            "../escape.png",
            "/escape.png",
            "assets/../escape.png",
            "assets/sub/x.png",
            "assets\\escape.png",
            "assets/C:escape.png",
            "extra.txt",
        ] {
            let archive = dir.archive(&zip(
                &[("theme.json", HOME), (name, b"x")],
                CompressionMethod::Stored,
            ));
            assert!(
                store
                    .begin_trial(&archive, current(), |_, _| Ok(()))
                    .is_err(),
                "{name}"
            );
            assert_eq!(store.active_dir().unwrap(), None);
            assert!(!root.join(STAGING).exists());
        }

        let mut bytes = zip(&[("theme.json", HOME)], CompressionMethod::Stored);
        bytes[30] = b'/'; // Local header name differs from the central name.
        assert!(zip_members(&bytes).is_err());
        let mut repeated = zip(
            &[
                ("theme.json", HOME),
                ("assets/A.png", b""),
                ("assets/a.png", b""),
            ],
            CompressionMethod::Stored,
        );
        assert!(zip_members(&repeated).is_err());
        repeated.truncate(8);
        assert!(zip_members(&repeated).is_err());
    }

    #[test]
    fn accepts_streaming_zip_descriptors_and_rejects_symlinks() {
        let mut stream = ZipWriter::new_stream(Vec::new());
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        stream.start_file("theme.json", options).unwrap();
        stream.write_all(HOME).unwrap();
        let bytes = stream.finish().unwrap().into_inner();
        let members = zip_members(&bytes).unwrap();
        assert_eq!(members[0].extract(&bytes).unwrap(), HOME);

        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .add_symlink("assets/a.png", "../theme.json", options)
            .unwrap();
        let bytes = writer.finish().unwrap().into_inner();
        assert!(zip_members(&bytes).is_err());
    }

    #[test]
    fn enforces_member_total_and_actual_expansion_sizes_and_crc() {
        let oversized = vec![0; MAX_MEMBER_BYTES + 1];
        let archive = zip(
            &[("theme.json", HOME), ("assets/a.png", &oversized)],
            CompressionMethod::Deflated,
        );
        assert!(zip_members(&archive).is_err());

        let at_limit = vec![0; MAX_MEMBER_BYTES];
        let mut entries = vec![("theme.json", HOME)];
        for name in [
            "assets/a.png",
            "assets/b.png",
            "assets/c.png",
            "assets/d.png",
            "assets/e.png",
            "assets/f.png",
            "assets/g.png",
            "assets/h.png",
        ] {
            entries.push((name, &at_limit));
        }
        assert!(zip_members(&zip(&entries, CompressionMethod::Deflated)).is_err());

        let mut archive = zip(&[("theme.json", HOME)], CompressionMethod::Stored);
        archive[30 + "theme.json".len()] ^= 0xff;
        let members = zip_members(&archive).unwrap();
        assert!(members[0].extract(&archive).is_err());

        let data = vec![0; 4_096];
        let mut archive = zip(&[("theme.json", &data)], CompressionMethod::Deflated);
        let central = archive.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        archive[22..26].copy_from_slice(&1u32.to_le_bytes());
        archive[central + 24..central + 28].copy_from_slice(&1u32.to_le_bytes());
        let members = zip_members(&archive).unwrap();
        assert!(members[0].extract(&archive).is_err());
    }

    #[test]
    fn validates_pngs_assets_and_preflight_before_activation() {
        let dir = TestDir::new();
        let store = ThemeStore::open(&dir.0.join("themes")).unwrap();
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, 1, 1);
        encoder.set_color(png::ColorType::Grayscale);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[0]).unwrap();
        writer.finish().unwrap();
        let mut theme: serde_json::Value = serde_json::from_slice(HOME).unwrap();
        theme["pages"]["home"]["portrait"]["underlay"] = serde_json::json!([{
            "placement": {"anchor": "center", "x": 500, "y": 500, "width": 106, "height": 106},
            "content": {"kind": "image", "asset": "assets/a.png"}
        }]);
        let theme = serde_json::to_vec(&theme).unwrap();
        for entries in [
            vec![("theme.json", theme.as_slice())],
            vec![
                ("theme.json", theme.as_slice()),
                ("assets/a.png", &png[..png.len() - 1]),
            ],
        ] {
            let archive = dir.archive(&zip(&entries, CompressionMethod::Stored));
            assert!(store
                .begin_trial(&archive, current(), |_, _| Ok(()))
                .is_err());
            assert_eq!(store.active_dir().unwrap(), None);
        }
        let archive = dir.archive(&zip(
            &[("theme.json", &theme), ("assets/a.png", &png)],
            CompressionMethod::Stored,
        ));
        let bad_preflight = store.begin_trial(&archive, current(), |_, staging| {
            assert!(staging.join("assets/a.png").is_file());
            Err(io::Error::other("preview failed"))
        });
        assert_eq!(bad_preflight.unwrap_err().to_string(), "preview failed");
        assert_eq!(store.active_dir().unwrap(), None);
        let live = store
            .begin_trial(&archive, current(), |_, _| Ok(()))
            .unwrap();
        assert_eq!(fs::read(live.join("assets/a.png")).unwrap(), png);
    }
}
