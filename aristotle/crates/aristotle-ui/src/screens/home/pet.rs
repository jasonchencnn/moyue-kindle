// SPDX-License-Identifier: AGPL-3.0-or-later
//! The desk pet: a companion ink-wash illustration seated snugly on top of the
//! "Continue reading" button, linked by a cross-margin ink trail in the right
//! gutter to a bottom-right nav bar cameo.
//!
//! All pet sprites are compiled into the binary as 8-bit coverage masks
//! (`0` = transparent, `255` = solid ink, `40..180` = diluted ink wash) so the
//! device renders them with crisp 16-level grayscale shading.

use crate::geom::{Density, Point, Rect, Size};
use crate::theme::INK;
use crate::tree::{Constraints, PaintCx, Widget};
use zeno::{Command, PathBuilder};

/// The cat, as a coverage mask of 287 x 280 pixels.
pub static CAT_MASK: &[u8] = include_bytes!("../../../assets/cat.mask");
/// The fish, as a coverage mask of 79 x 150 pixels.
static FISH_MASK: &[u8] = include_bytes!("../../../assets/fish.mask");

/// The size of the cat's picture.
pub const CAT: (i32, i32) = (287, 280);
/// The size of the fish's picture.
pub const FISH: (i32, i32) = (79, 150);

/// Native size of the 3 ink-wash pet main illustrations.
pub const PET_MAIN: (i32, i32) = (288, 288);
/// Native size of the 3 pet bottom-right cameo illustrations.
pub const PET_CAMEO: (i32, i32) = (128, 128);

static TOTORO_MASK: &[u8] = include_bytes!("../../../assets/pets/totoro.mask");
static TOTORO_ACC_MASK: &[u8] = include_bytes!("../../../assets/pets/totoro_acc.mask");

static OWL_MASK: &[u8] = include_bytes!("../../../assets/pets/owl.mask");
static OWL_ACC_MASK: &[u8] = include_bytes!("../../../assets/pets/owl_acc.mask");

static CRANE_MASK: &[u8] = include_bytes!("../../../assets/pets/crane.mask");
static CRANE_ACC_MASK: &[u8] = include_bytes!("../../../assets/pets/crane_acc.mask");

/// The 4 built-in E-Ink desk pets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PetKind {
    /// 垂钓斗笠猫（经典默认宠物）
    #[default]
    FishingCat,
    /// 荷叶龙猫
    Totoro,
    /// 博士猫头鹰
    ScholarOwl,
    /// 水墨仙鹤
    InkCrane,
}

impl PetKind {
    /// All 4 desk pets in cycling order.
    pub const ALL: [PetKind; 4] = [
        PetKind::FishingCat,
        PetKind::Totoro,
        PetKind::ScholarOwl,
        PetKind::InkCrane,
    ];

    /// Total number of desk pet variants.
    pub const COUNT: usize = 4;

    /// Returns the pet at `idx`, wrapping around modulo [`Self::COUNT`].
    pub fn from_index(idx: usize) -> Self {
        Self::ALL[idx % Self::COUNT]
    }

    /// Returns the 0-based index of this pet in [`Self::ALL`].
    pub fn to_index(self) -> usize {
        match self {
            PetKind::FishingCat => 0,
            PetKind::Totoro => 1,
            PetKind::ScholarOwl => 2,
            PetKind::InkCrane => 3,
        }
    }

    /// Returns the next pet in the cycle, wrapping from the last back to the first.
    pub fn next(self) -> Self {
        Self::from_index(self.to_index() + 1)
    }

    /// Human-readable Chinese display label for this pet.
    pub fn label(self) -> &'static str {
        match self {
            PetKind::FishingCat => "垂钓斗笠猫",
            PetKind::Totoro => "荷叶龙猫",
            PetKind::ScholarOwl => "博士猫头鹰",
            PetKind::InkCrane => "水墨仙鹤",
        }
    }

    /// Returns the main illustration coverage mask and its native `(width, height)`.
    pub fn main_mask(self) -> (&'static [u8], (i32, i32)) {
        match self {
            PetKind::FishingCat => (CAT_MASK, CAT),
            PetKind::Totoro => (TOTORO_MASK, PET_MAIN),
            PetKind::ScholarOwl => (OWL_MASK, PET_MAIN),
            PetKind::InkCrane => (CRANE_MASK, PET_MAIN),
        }
    }

    /// Returns the bottom-right cameo coverage mask and its native `(width, height)`.
    pub fn accessory_mask(self) -> (&'static [u8], (i32, i32)) {
        match self {
            PetKind::FishingCat => (FISH_MASK, FISH),
            PetKind::Totoro => (TOTORO_ACC_MASK, PET_CAMEO),
            PetKind::ScholarOwl => (OWL_ACC_MASK, PET_CAMEO),
            PetKind::InkCrane => (CRANE_ACC_MASK, PET_CAMEO),
        }
    }

    /// Relative vertical anchor (0.0 = top, 1.0 = bottom) on the pet's right
    /// side where the cross-margin ink trail emerges.
    fn trail_anchor_y_ratio(self) -> f32 {
        match self {
            PetKind::FishingCat => 0.04,
            PetKind::Totoro => 0.36,
            PetKind::ScholarOwl => 0.54,
            PetKind::InkCrane => 0.38,
        }
    }
}

/// The width of the prototype's content area: 1264 less two 88 px margins.
const REF_CONTENT: i32 = 1088;
/// The width of the fishing line.
const LINE_W: i32 = 2;
/// The left of the cat's picture, in the content area's pixels.
const CAT_LEFT: i32 = 835;
/// The top of the cat's picture, in the content area's pixels.
const CAT_TOP: i32 = 44;
/// The left of the rod's tip inside the cat's picture.
const ROD_TIP: i32 = 285;
/// The top of the fishing line, in the content area's pixels.
const LINE_TOP: i32 = 53;
/// The hook's left inside the fish's picture.
const HOOK: i32 = 39;
/// The top of the fish's picture, above the top of the navigation bar.
const FISH_TOP: i32 = -2;

/// Where the pieces of the pet stand.
#[derive(Clone, Copy, Debug, Default)]
pub struct Geometry {
    /// The main pet illustration seated on the Continue reading button.
    pub cat: Rect,
    /// The vertical fishing line for [`PetKind::FishingCat`]; empty for others.
    pub line: Rect,
    /// The bottom-right cameo illustration (`fish` for [`PetKind::FishingCat`]).
    pub fish: Rect,
    /// Safe right-margin corridor (`zone_b`) for cross-margin ink trails.
    pub trail_zone: Rect,
    /// Origin point on the pet's right side where the ink trail starts.
    pub trail_start: Point,
    /// End point at the top of the bottom-right cameo where the trail lands.
    pub trail_end: Point,
    /// Tap-safe bounding rect for `action::PET` (clipped above `btn_rect.y`).
    pub hit: Rect,
    /// Screen DPI scale (`dpi / 300.0`) for stroke thickness.
    pub dpi_scale: f32,
}

impl Geometry {
    /// Legacy prototype placement helper for [`PetKind::FishingCat`].
    pub fn new(content: Rect, screen_wide: i32, nav_top: i32) -> Self {
        let k = content.w as f32 / REF_CONTENT as f32;
        let x = |v: i32| content.x + (v as f32 * k).round() as i32;
        let cat_x = x(CAT_LEFT);
        let line_left = (cat_x + ROD_TIP).min(screen_wide - FISH.0 + HOOK - LINE_W);
        let cat = Rect::new(line_left - ROD_TIP, content.y + CAT_TOP, CAT.0, CAT.1);
        let line_top = content.y + LINE_TOP;
        let line = Rect::new(line_left, line_top, LINE_W, (nav_top - line_top).max(0));
        let fish = Rect::new(line_left - HOOK, nav_top + FISH_TOP, FISH.0, FISH.1);
        Geometry {
            cat,
            line,
            fish,
            trail_zone: Rect::default(),
            trail_start: Point::default(),
            trail_end: Point::default(),
            hit: cat,
            dpi_scale: 1.0,
        }
    }

    /// Places and scales [`PetKind::FishingCat`] for `card` when no explicit
    /// button rectangle is provided.
    pub fn for_card(
        content: Rect,
        card: Rect,
        screen_wide: i32,
        nav_top: i32,
        density: Density,
    ) -> Self {
        Self::for_card_kind(
            PetKind::FishingCat,
            content,
            card,
            screen_wide,
            nav_top,
            density,
        )
    }

    /// Places and scales any [`PetKind`] using fallback button/nav metrics
    /// derived from `card` and `nav_top`.
    pub fn for_card_kind(
        kind: PetKind,
        content: Rect,
        card: Rect,
        screen_wide: i32,
        nav_top: i32,
        density: Density,
    ) -> Self {
        let dpi_scale = density.dpi() as f32 / 300.0;
        let est_btn_w = (card.w as f32 * 0.40).round() as i32;
        let est_btn_h = (84.0 * dpi_scale).round().max(32.0) as i32;
        let est_pad = (32.0 * dpi_scale).round() as i32;
        let btn_rect = Rect::new(
            card.right() - est_pad - est_btn_w,
            card.bottom() - est_pad - est_btn_h,
            est_btn_w,
            est_btn_h,
        );
        let nav_h = (152.0 * dpi_scale).round().max(48.0) as i32;
        let nav_rect = Rect::new(0, nav_top, screen_wide, nav_h);
        let mine_right = ((screen_wide as f32 * 0.805).round() as i32).min(screen_wide);
        Self::for_card_kind_anchored(
            kind,
            content,
            card,
            btn_rect,
            screen_wide,
            nav_rect,
            mine_right,
            density,
        )
    }

    /// Places and scales any [`PetKind`] strictly anchored to the real
    /// `btn_rect` ("Continue reading >") top edge, with the cross-margin trail
    /// strictly inside `zone_b` and the cameo cleanly inside `zone_c` clear of
    /// `mine_right`.
    #[allow(clippy::too_many_arguments)]
    pub fn for_card_kind_anchored(
        kind: PetKind,
        _content: Rect,
        card: Rect,
        btn_rect: Rect,
        screen_wide: i32,
        nav_rect: Rect,
        mine_right: i32,
        density: Density,
    ) -> Self {
        let dpi_scale = density.dpi() as f32 / 300.0;
        let seat_overlap = (3.5 * dpi_scale).round().clamp(2.0, 5.0) as i32;
        let avail_h = (btn_rect.y - card.y).max(32);

        if kind == PetKind::FishingCat {
            return Self::for_fishing_cat_anchored(
                card,
                btn_rect,
                screen_wide,
                nav_rect,
                mine_right,
                dpi_scale,
                seat_overlap,
                avail_h,
            );
        }

        // Part 1: Main pet seated/lying snugly on `btn_rect.y`.
        let target = (296.0 * dpi_scale)
            .min(avail_h as f32 * 1.02)
            .min(btn_rect.w as f32 * 0.90)
            .max(32.0);
        let main_w = target.round() as i32;
        let main_h = main_w;

        let btn_cx = btn_rect.x + (btn_rect.w as f32 * 0.54).round() as i32;
        let min_x = btn_rect.x.max(card.x + card.w / 2);
        let max_x = (screen_wide - main_w - 4).max(0);
        let main_x = (btn_cx - main_w / 2).max(min_x).clamp(0, max_x);

        let main_bottom = btn_rect.y + seat_overlap;
        let main_y = (main_bottom - main_h).max(0);
        let cat = Rect::new(main_x, main_y, main_w, main_h);

        // Clip tap hit target strictly above `btn_rect.y` so tapping the button
        // never hits `action::PET`.
        let hit_h = (btn_rect.y - main_y).max(1).min(main_h);
        let hit = Rect::new(main_x, main_y, main_w, hit_h);

        // Part 3: Bottom-right cameo inside `zone_c_nav_right`, completely clear
        // of the Mine tab icon & label and screen right edge.
        let mine_clearance = (36.0 * dpi_scale).round() as i32;
        let min_cameo_x = ((screen_wide as f32 * 0.85).ceil() as i32)
            .max(mine_right + mine_clearance)
            .min((screen_wide - 30).max(0));
        let max_cameo_right = (screen_wide - 6).max(min_cameo_x + 24);
        let avail_c_w = (max_cameo_right - min_cameo_x).max(24);
        let avail_c_h = nav_rect.h.max(24);
        let cameo_size = (128.0 * dpi_scale)
            .min(avail_c_w as f32 * 0.92)
            .min(avail_c_h as f32 * 0.88)
            .round()
            .max(24.0) as i32;
        let cameo_x = (min_cameo_x + (avail_c_w - cameo_size) / 2)
            .clamp(min_cameo_x, (max_cameo_right - cameo_size).max(min_cameo_x));
        let cameo_y = nav_rect.y + ((avail_c_h - cameo_size) / 2).max(0);
        let fish = Rect::new(cameo_x, cameo_y, cameo_size, cameo_size);

        // Part 2: Right-margin corridor (`zone_b_right_margin`).
        let corr_left = (card.right() + 4).min((screen_wide - 8).max(0));
        let corr_right = (screen_wide - 4).max(corr_left + 4);
        let start_x = (cat.x + (cat.w as f32 * 0.91).round() as i32).min(corr_right - 2);
        let start_y = cat.y + (cat.h as f32 * kind.trail_anchor_y_ratio()).round() as i32;
        let end_x = fish.x + fish.w / 2;
        let end_y = fish.y + (fish.h as f32 * 0.14).round() as i32;
        let trail_zone = Rect::new(
            corr_left,
            start_y.min(end_y),
            (corr_right - corr_left).max(4),
            (end_y - start_y).max(0),
        );

        Geometry {
            cat,
            line: Rect::default(),
            fish,
            trail_zone,
            trail_start: Point {
                x: start_x,
                y: start_y,
            },
            trail_end: Point { x: end_x, y: end_y },
            hit,
            dpi_scale,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn for_fishing_cat_anchored(
        card: Rect,
        btn_rect: Rect,
        screen_wide: i32,
        nav_rect: Rect,
        mine_right: i32,
        dpi_scale: f32,
        seat_overlap: i32,
        avail_h: i32,
    ) -> Self {
        let scale = dpi_scale
            .min((avail_h as f32 * 1.02) / CAT.1 as f32)
            .min((btn_rect.w as f32 * 1.12) / CAT.0 as f32)
            .max(0.2);

        let cat_w = (CAT.0 as f32 * scale).round().max(1.0) as i32;
        let cat_h = (CAT.1 as f32 * scale).round().max(1.0) as i32;
        let fish_w = (FISH.0 as f32 * scale).round().max(1.0) as i32;
        let fish_h = (FISH.1 as f32 * scale).round().max(1.0) as i32;
        let line_w = (LINE_W as f32 * dpi_scale).round().max(1.0) as i32;

        let rod_tip_scaled = (ROD_TIP as f32 * scale).round() as i32;
        let hook_scaled = (HOOK as f32 * scale).round() as i32;
        let right_margin = (screen_wide - card.right()).max(0);
        let mine_clearance = (24.0 * dpi_scale).round() as i32;
        let min_fish_x =
            ((screen_wide as f32 * 0.85).ceil() as i32).max(mine_right + mine_clearance);

        let desired_line_x = card.right() + ((right_margin as f32 * 0.42).round() as i32).max(4);
        let max_line_x = (screen_wide - fish_w + hook_scaled - 4)
            .min(screen_wide - line_w - 2)
            .max(0);
        let line_x_target = desired_line_x.max(min_fish_x + hook_scaled).min(max_line_x);

        let min_cat_x = (btn_rect.x - (16.0 * dpi_scale).round() as i32).max(card.x + card.w / 2);
        let max_cat_x = (screen_wide - cat_w).max(0);
        let cat_x = (line_x_target - rod_tip_scaled)
            .max(min_cat_x)
            .clamp(0, max_cat_x);

        // Seat the book stack bottom flush on `btn_rect.y + seat_overlap`.
        let cat_bottom = btn_rect.y + seat_overlap;
        let cat_y = (cat_bottom - cat_h).max(0);
        let cat = Rect::new(cat_x, cat_y, cat_w, cat_h);

        let line_x = (cat_x + rod_tip_scaled).min(screen_wide - line_w - 2);
        let line_top = cat_y + (9.5 * scale).round() as i32;
        let fish_x = (line_x - hook_scaled).clamp(
            min_fish_x.min((screen_wide - fish_w).max(0)),
            (screen_wide - fish_w).max(0),
        );
        let fish_y = (nav_rect.y + (FISH_TOP as f32 * scale).round() as i32).clamp(
            nav_rect.y - 4,
            (nav_rect.bottom() - fish_h).max(nav_rect.y - 4),
        );
        let line_bottom = nav_rect.y.max(line_top);
        let line = Rect::new(line_x, line_top, line_w, (line_bottom - line_top).max(0));
        let fish = Rect::new(fish_x, fish_y, fish_w, fish_h);

        let hit_h = (btn_rect.y - cat_y).max(1).min(cat_h);
        let hit = Rect::new(cat_x, cat_y, cat_w, hit_h);

        Geometry {
            cat,
            line,
            fish,
            trail_zone: line,
            trail_start: Point {
                x: line_x,
                y: line_top,
            },
            trail_end: Point {
                x: line_x,
                y: line_bottom,
            },
            hit,
            dpi_scale,
        }
    }
}

/// The desk pet, drawn over the home screen.
pub struct Pet {
    /// Which desk pet illustration is currently displayed.
    pub kind: PetKind,
    /// Where the pieces stand, once the screen has been laid out.
    pub geometry: Geometry,
    /// False when the setting turns the pet off.
    pub active: bool,
}

impl Pet {
    /// A default [`PetKind::FishingCat`] pet with no place yet; the screen
    /// fills its geometry in after layout.
    pub fn new() -> Self {
        Self::with_kind(PetKind::FishingCat)
    }

    /// Creates a pet of the given [`PetKind`] with empty initial geometry.
    pub fn with_kind(kind: PetKind) -> Self {
        Pet {
            kind,
            geometry: Geometry::default(),
            active: true,
        }
    }

    /// Returns the tappable bounding rectangle of the pet's main figure, used
    /// by the home screen to cycle to the next pet on tap.
    pub fn hit_rect(&self) -> Rect {
        if !self.active {
            return Rect::default();
        }
        if !self.geometry.hit.is_empty() {
            self.geometry.hit
        } else {
            self.geometry.cat
        }
    }
}

impl Default for Pet {
    fn default() -> Self {
        Self::new()
    }
}

fn paint_mask_rect(
    p: &mut crate::canvas::Painter<'_>,
    dest: Rect,
    mask: &[u8],
    native: (i32, i32),
) {
    if dest.is_empty() {
        return;
    }
    if dest.w == native.0 && dest.h == native.1 {
        p.blend_mask(dest.x, dest.y, native.0 as u32, native.1 as u32, mask, INK);
    } else {
        let scaled = crate::status::scale_mask(
            mask,
            native.0 as usize,
            native.1 as usize,
            dest.w as usize,
            dest.h as usize,
        );
        p.blend_mask(dest.x, dest.y, dest.w as u32, dest.h as u32, &scaled, INK);
    }
}

/// Draws a calligraphic ink leaf from `(x, y)` with direction `(dx, dy)`.
fn draw_leaf(
    p: &mut crate::canvas::Painter<'_>,
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    width: f32,
    gray: u8,
) {
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let nx = -dy / len * width;
    let ny = dx / len * width;
    let mx = x + dx * 0.42;
    let my = y + dy * 0.42;
    let mut path: Vec<Command> = Vec::new();
    path.move_to([x, y]);
    path.quad_to([mx + nx, my + ny], [x + dx, y + dy]);
    path.quad_to([mx - nx * 0.55, my - ny * 0.55], [x, y]);
    path.close();
    p.fill_path(&path, None, gray);
}

/// Draws a delicate falling feather centered at `(cx, cy)`.
fn draw_feather(p: &mut crate::canvas::Painter<'_>, cx: f32, cy: f32, len: f32, tilt: f32, s: f32) {
    let dx = len * tilt.cos();
    let dy = len * tilt.sin();
    let x0 = cx - dx * 0.5;
    let y0 = cy - dy * 0.5;
    let x1 = cx + dx * 0.5;
    let y1 = cy + dy * 0.5;
    draw_leaf(p, x0, y0, dx, dy, len * 0.24, 0x78);
    let mut rachis: Vec<Command> = Vec::new();
    rachis.move_to([x0 - dx * 0.14, y0 - dy * 0.14]);
    rachis.line_to([x1, y1]);
    p.stroke_path(&rachis, (1.8 * s).max(1.0), None, INK);
}

/// Renders the per-pet cross-margin ink trail (Part 2) strictly inside
/// `geom.trail_zone` connecting `geom.trail_start` to `geom.trail_end`.
fn paint_ink_trail(p: &mut crate::canvas::Painter<'_>, kind: PetKind, g: &Geometry) {
    if kind == PetKind::FishingCat || g.trail_zone.h <= 16 {
        return;
    }
    let s = g.dpi_scale.max(0.5);
    let sx = g.trail_start.x as f32;
    let sy = g.trail_start.y as f32;
    let ex = g.trail_end.x as f32;
    let ey = g.trail_end.y as f32;

    let z_left = g.trail_zone.x as f32 + 2.0 * s;
    let z_right = (g.trail_zone.right() as f32 - 2.0 * s).max(z_left + 4.0);
    let cx = (z_left + z_right) * 0.5;
    let half_w = ((z_right - z_left) * 0.42).max(4.0);
    let dy = (ey - sy).max(1.0);
    let at_y = |t: f32| sy + dy * t;

    match kind {
        PetKind::FishingCat => {}
        PetKind::Totoro => {
            // Slanted light-ink rain streaks + a tiny falling acorn.
            let streaks: [(f32, f32, f32, u8); 7] = [
                (0.08, 0.35, 38.0, 0x70),
                (0.20, -0.30, 44.0, 0x90),
                (0.34, 0.45, 34.0, 0x60),
                (0.50, -0.25, 48.0, 0x88),
                (0.66, 0.30, 36.0, 0x68),
                (0.80, -0.35, 42.0, 0x90),
                (0.92, 0.20, 30.0, 0x70),
            ];
            for (t, xoff, len, gray) in streaks {
                let x0 = (cx + half_w * xoff).clamp(z_left + 4.0 * s, z_right - 2.0 * s);
                let y0 = at_y(t);
                let mut rain: Vec<Command> = Vec::new();
                rain.move_to([x0, y0]);
                rain.line_to([x0 - 8.0 * s, y0 + len * s]);
                p.stroke_path(&rain, (1.8 * s).max(1.0), None, gray);
            }
            // Tiny ink acorn drifting at mid-height.
            let ax = cx;
            let ay = at_y(0.56);
            p.fill_circle(
                Point {
                    x: ax.round() as i32,
                    y: (ay + 3.0 * s).round() as i32,
                },
                5.5 * s,
                0x60,
            );
            let mut cap: Vec<Command> = Vec::new();
            cap.move_to([ax - 6.5 * s, ay]);
            cap.quad_to([ax, ay - 6.0 * s], [ax + 6.5 * s, ay]);
            cap.close();
            p.fill_path(&cap, None, INK);
        }
        PetKind::ScholarOwl => {
            // Faint S-curve air trail + 3 falling ink feathers.
            let mut air: Vec<Command> = Vec::new();
            air.move_to([sx, sy]);
            air.curve_to(
                [cx + half_w * 0.65, at_y(0.24)],
                [cx - half_w * 0.65, at_y(0.62)],
                [ex, ey],
            );
            p.stroke_path(&air, (1.6 * s).max(1.0), None, 0xB8);

            draw_feather(p, cx + half_w * 0.25, at_y(0.24), 22.0 * s, 0.65, s);
            draw_feather(p, cx - half_w * 0.22, at_y(0.52), 20.0 * s, -0.55, s);
            draw_feather(p, cx + half_w * 0.18, at_y(0.78), 18.0 * s, 0.50, s);
        }
        PetKind::InkCrane => {
            // Minimalist Song-dynasty drifting ink cloud + sparse pine needles.
            let cy1 = at_y(0.24);
            let mut cloud: Vec<Command> = Vec::new();
            cloud.move_to([z_left + 2.0 * s, cy1]);
            cloud.curve_to(
                [cx + half_w * 0.65, cy1 - 10.0 * s],
                [cx - half_w * 0.65, cy1 + 18.0 * s],
                [z_right - 2.0 * s, cy1 + 10.0 * s],
            );
            p.stroke_path(&cloud, (3.2 * s).max(1.5), None, 0x98);

            // Sparse pine twig & needles at mid-height.
            let py = at_y(0.58);
            let mut twig: Vec<Command> = Vec::new();
            twig.move_to([z_right - 2.0 * s, py - 14.0 * s]);
            twig.quad_to([cx, py - 4.0 * s], [z_left + 8.0 * s, py + 12.0 * s]);
            p.stroke_path(&twig, (2.4 * s).max(1.2), None, 0x38);

            for (ox, oy, ang) in [
                (0.0_f32, -2.0_f32, -2.5_f32),
                (0.0, -2.0, -2.1),
                (0.0, -2.0, -1.7),
                (-6.0, 4.0, 2.4),
                (-6.0, 4.0, 2.0),
            ] {
                let bx = cx + ox * s;
                let by = py + oy * s;
                let mut needle: Vec<Command> = Vec::new();
                needle.move_to([bx, by]);
                needle.line_to([bx + 16.0 * s * ang.cos(), by + 16.0 * s * ang.sin()]);
                p.stroke_path(&needle, (1.6 * s).max(1.0), None, 0x48);
            }

            // Faint vertical misty echo down toward the skiff.
            let mut mist: Vec<Command> = Vec::new();
            mist.move_to([cx, at_y(0.76)]);
            mist.quad_to([cx + half_w * 0.35, at_y(0.86)], [ex, ey]);
            p.stroke_path(&mist, (1.8 * s).max(1.0), None, 0xB8);
        }
    }
}

impl Widget for Pet {
    fn measure(&mut self, c: Constraints, _text: &mut crate::text::TextEngine) -> Size {
        c.constrain(c.max)
    }

    fn paint(&self, _rect: Rect, cx: &mut PaintCx) {
        if !self.active {
            return;
        }
        let p = &mut *cx.painter;
        // 1. Cross-margin trail first (or fishing line for FishingCat) so the
        //    main pet illustration cleanly overlaps its origin.
        if self.kind == PetKind::FishingCat {
            if self.geometry.line.h > 0 {
                p.fill_rect(self.geometry.line, INK);
            }
        } else {
            paint_ink_trail(p, self.kind, &self.geometry);
        }
        // 2. Main pet illustration seated on the Continue reading button.
        let (main_mask, main_size) = self.kind.main_mask();
        paint_mask_rect(p, self.geometry.cat, main_mask, main_size);
        // 3. Bottom-right nav bar cameo.
        let (acc_mask, acc_size) = self.kind.accessory_mask();
        paint_mask_rect(p, self.geometry.fish, acc_mask, acc_size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: i32 = 1264;
    const H: i32 = 1680;
    const MARGIN: i32 = 88;
    const NAV: i32 = 152;

    const FIVE_PANELS: [(i32, i32, u16); 5] = [
        (600, 800, 167),
        (758, 1024, 212),
        (1072, 1448, 300),
        (1264, 1680, 300),
        (1860, 2480, 300),
    ];

    fn geometry() -> Geometry {
        let content = Rect::new(MARGIN, 88 + 28 + 194, W - 2 * MARGIN, 0);
        Geometry::new(content, W, H - NAV)
    }

    #[test]
    fn the_cat_sits_where_the_prototype_puts_it() {
        let g = geometry();
        assert_eq!(g.cat, Rect::new(923, 354, 287, 280));
    }

    #[test]
    fn the_line_hangs_from_the_tip_of_the_rod_to_the_hook() {
        let g = geometry();
        assert_eq!(g.line.x, 1208);
        assert_eq!(g.line.y, 363);
        assert_eq!(g.line.w, 2);
        assert_eq!(g.line.bottom(), 1528);
    }

    #[test]
    fn the_fish_bites_the_hook_at_the_top_of_the_navigation_bar() {
        let g = geometry();
        assert_eq!(g.fish, Rect::new(1169, 1526, 79, 150));
    }

    #[test]
    fn the_line_meets_the_hook_of_the_fish() {
        let g = geometry();
        let hook = g.fish.x + 40;
        assert!(g.line.x <= hook && hook < g.line.right());
    }

    #[test]
    fn the_line_meets_the_rod_and_the_hook_on_every_panel() {
        for (w, h, dpi) in FIVE_PANELS {
            let density = Density::new(dpi).unwrap();
            let margin = (w as f32 * 0.056).round() as i32;
            let content = Rect::new(margin, (h as f32 * 0.25) as i32, w - 2 * margin, 0);
            let card = Rect::new(
                margin,
                content.y + 40,
                w - 2 * margin,
                (h as f32 * 0.24) as i32,
            );
            let nav_h = (152.0 * dpi as f32 / 300.0).round().max(48.0) as i32;
            let nav_top = h - nav_h;
            let g = Geometry::for_card(content, card, w, nav_top, density);
            let scale = g.cat.w as f32 / CAT.0 as f32;
            let tip = g.cat.x + (285.0 * scale).round() as i32;
            assert!(
                (g.line.x - tip).abs() <= 2,
                "{w}x{h}: the line starts at {} but the rod tip is at {tip}",
                g.line.x
            );
            assert!(
                g.cat.x >= 0 && g.cat.right() <= w,
                "{w}x{h}: the cat is off-screen"
            );
            assert!(g.line.x + g.line.w <= w, "{w}x{h}: the line is off-screen");
            assert!(
                g.fish.x >= 0 && g.fish.right() <= w,
                "{w}x{h}: the fish is off-screen"
            );
        }
    }

    #[test]
    fn the_pet_stays_on_a_narrower_screen() {
        let margin = 71;
        let content = Rect::new(margin, 116, 1072 - 2 * margin, 0);
        let g = Geometry::new(content, 1072, 1448 - NAV);
        assert!(g.cat.x >= 0 && g.cat.right() <= 1072);
        assert!(g.line.x < 1072);
        assert!(g.fish.right() <= 1072);
    }

    #[test]
    fn all_four_pets_mask_lengths_match_dimensions() {
        assert_eq!(PetKind::COUNT, 4);
        assert_eq!(PetKind::ALL.len(), PetKind::COUNT);
        for kind in PetKind::ALL {
            let (main_mask, (mw, mh)) = kind.main_mask();
            assert_eq!(
                main_mask.len(),
                (mw * mh) as usize,
                "{kind:?} main mask length mismatch"
            );
            let (acc_mask, (aw, ah)) = kind.accessory_mask();
            assert_eq!(
                acc_mask.len(),
                (aw * ah) as usize,
                "{kind:?} accessory mask length mismatch"
            );
            assert!(!kind.label().is_empty(), "{kind:?} label must not be empty");
        }
    }

    #[test]
    fn all_four_pets_stay_within_safe_bounds_on_five_panels() {
        for (w, h, dpi) in FIVE_PANELS {
            let density = Density::new(dpi).unwrap();
            let margin = (w as f32 * 0.056).round() as i32;
            let content = Rect::new(margin, (h as f32 * 0.25) as i32, w - 2 * margin, 0);
            let card = Rect::new(
                margin,
                content.y + 40,
                w - 2 * margin,
                (h as f32 * 0.24) as i32,
            );
            let nav_h = (152.0 * dpi as f32 / 300.0).round().max(48.0) as i32;
            let nav_top = h - nav_h;
            for kind in PetKind::ALL {
                let g = Geometry::for_card_kind(kind, content, card, w, nav_top, density);
                assert!(
                    g.cat.x >= 0 && g.cat.y >= 0 && g.cat.right() <= w && g.cat.bottom() <= h,
                    "{w}x{h} {kind:?}: main {:?} out of screen bounds",
                    g.cat
                );
                assert!(
                    g.fish.x >= 0 && g.fish.y >= 0 && g.fish.right() <= w && g.fish.bottom() <= h,
                    "{w}x{h} {kind:?}: cameo {:?} out of screen bounds",
                    g.fish
                );
                assert!(
                    !g.hit.is_empty() && g.hit.x >= 0 && g.hit.right() <= w,
                    "{w}x{h} {kind:?}: hit {:?} invalid",
                    g.hit
                );
            }
        }
    }

    #[test]
    fn all_four_pets_anchor_to_button_and_avoid_mine_on_ko2_pw4_pw2() {
        // Real layout metrics from `zones_metrics.json`.
        let cases: [(&str, i32, i32, u16, Rect, Rect, Rect, i32); 3] = [
            (
                "KO2",
                1264,
                1680,
                300,
                Rect::new(88, 359, 1088, 432),
                Rect::new(714, 667, 426, 88),
                Rect::new(0, 1528, 1264, 152),
                1016,
            ),
            (
                "PW4",
                1072,
                1448,
                300,
                Rect::new(88, 301, 896, 372),
                Rect::new(571, 569, 389, 80),
                Rect::new(0, 1296, 1072, 152),
                856,
            ),
            (
                "PW2",
                758,
                1024,
                212,
                Rect::new(62, 213, 634, 255),
                Rect::new(412, 397, 268, 55),
                Rect::new(0, 917, 758, 107),
                605,
            ),
        ];

        for (name, w, h, dpi, card, btn, nav, mine_right) in cases {
            let density = Density::new(dpi).unwrap();
            let content = Rect::new(card.x, card.y - 40, card.w, 0);
            for kind in PetKind::ALL {
                let g = Geometry::for_card_kind_anchored(
                    kind, content, card, btn, w, nav, mine_right, density,
                );
                let delta = g.cat.bottom() - btn.y;
                assert!(
                    (-2..=6).contains(&delta),
                    "{name} {kind:?}: cat bottom {} vs btn.y {} (delta={delta})",
                    g.cat.bottom(),
                    btn.y
                );
                assert!(
                    g.cat.x >= card.x + card.w / 2 && g.cat.right() <= w,
                    "{name} {kind:?}: cat {:?} out of right-half bounds",
                    g.cat
                );
                assert!(
                    g.hit.bottom() <= btn.y,
                    "{name} {kind:?}: hit rect {:?} overlaps button {:?}",
                    g.hit,
                    btn
                );
                assert!(
                    g.fish.x > mine_right && g.fish.right() <= w && g.fish.bottom() <= h,
                    "{name} {kind:?}: cameo {:?} overlaps mine_right={mine_right} or exits screen {w}x{h}",
                    g.fish
                );
            }
        }
    }

    #[test]
    fn pet_kind_cycles_through_all_four_and_wraps() {
        let mut cur = PetKind::FishingCat;
        for idx in 0..PetKind::COUNT {
            assert_eq!(cur.to_index(), idx);
            assert_eq!(PetKind::from_index(idx), cur);
            assert_eq!(PetKind::from_index(idx + PetKind::COUNT * 3), cur);
            cur = cur.next();
        }
        assert_eq!(cur, PetKind::FishingCat);

        // Legacy persisted indices >= 4 wrap safely without panicking.
        assert_eq!(PetKind::from_index(4), PetKind::FishingCat);
        assert_eq!(PetKind::from_index(5), PetKind::Totoro);
        assert_eq!(PetKind::from_index(6), PetKind::ScholarOwl);
        assert_eq!(PetKind::from_index(9), PetKind::Totoro);

        let mut pet = Pet::with_kind(PetKind::Totoro);
        assert_eq!(pet.kind, PetKind::Totoro);
        pet.geometry.cat = Rect::new(100, 50, 120, 120);
        assert_eq!(pet.hit_rect(), Rect::new(100, 50, 120, 120));
        pet.active = false;
        assert!(pet.hit_rect().is_empty());
    }
}
