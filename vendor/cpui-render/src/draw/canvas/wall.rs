// Modified from cpui-render 0.4.3 by Winc-MiniFive; see vendor/README.md.
//! Background images showing through surfaces; see `Renderer::set_wallpaper`.

use super::{Canvas, IRect};
use crate::Color;

/// The background image premultiplied by its opacity, with the image column and row of each
/// canvas column and row.
#[derive(Clone, Copy)]
pub(crate) struct Wall<'a> {
    pub(crate) px: &'a [u32],
    pub(crate) width: usize,
    pub(crate) xmap: &'a [u32],
    pub(crate) ymap: &'a [u32],
    /// Canvas area the image covers; only the surface color shows outside it.
    pub(crate) span: IRect,
    /// One minus the image's opacity: how much of a surface's color shows.
    pub(crate) keep: f32,
}

impl<'a> Wall<'a> {
    /// Returns the surface of `color`, which is opaque.
    pub(crate) fn tinted(self, color: Color) -> Tinted<'a> {
        let part = |c: f32| (c.clamp(0.0, 1.0) * self.keep * 255.0).round() as u32;
        Tinted {
            wall: Some(self),
            alpha: 255,
            k: 0xff00_0000 | (part(color.r) << 16) | (part(color.g) << 8) | part(color.b),
            plain: color.argb() | 0xff00_0000,
        }
    }
}

/// A surface color the image shows through: an image pixel plus `k` is the final color.
///
/// Channel sums stay at most 255 (see `Wallpaper::new`), so packed addition never carries.
#[derive(Clone, Copy)]
pub(crate) struct Tinted<'a> {
    /// `None` when only the opacity of the background applies.
    pub(crate) wall: Option<Wall<'a>>,
    /// Opacity (0–255) of the window background; results are premultiplied by it.
    pub(crate) alpha: u32,
    /// The surface color times one minus the image opacity, opaque.
    pub(crate) k: u32,
    /// The surface color itself, opaque, used outside the image.
    pub(crate) plain: u32,
}

/// Premultiplies the opaque `px` by `alpha` (0–255).
#[inline(always)]
fn premultiplied(px: u32, alpha: u32) -> u32 {
    if alpha == 255 {
        return px;
    }
    let part = |shift: u32| super::div255(((px >> shift) & 0xff) * alpha) << shift;
    (alpha << 24) | part(16) | part(8) | part(0)
}

impl<'a> Tinted<'a> {
    /// Returns what a surface of the opaque `color` writes: the image over it, if any, then all
    /// of it at `alpha` (0–255). It replaces what is beneath.
    pub(crate) fn backed(wall: Option<Wall<'a>>, color: Color, alpha: u32) -> Self {
        let plain = color.argb() | 0xff00_0000;
        let tint = wall.map(|wall| wall.tinted(color));
        Tinted {
            wall,
            alpha,
            k: tint.map_or(plain, |tint| tint.k),
            plain,
        }
    }
}

impl Tinted<'_> {
    /// Returns the color at canvas pixel `(x, y)`.
    pub(super) fn at(&self, x: i32, y: i32) -> u32 {
        let plain = || premultiplied(self.plain, self.alpha);
        let Some(wall) = &self.wall else {
            return plain();
        };
        let span = wall.span;
        if x < span.x0 || x >= span.x1 || y < span.y0 || y >= span.y1 {
            return plain();
        }
        let row = wall.ymap[y as usize] as usize * wall.width;
        premultiplied(wall.px[row + wall.xmap[x as usize] as usize] + self.k, self.alpha)
    }

    /// Writes the colors of canvas row `y` from column `x0` into `row`.
    pub(super) fn write(&self, y: i32, x0: i32, row: &mut [u32]) {
        let plain = premultiplied(self.plain, self.alpha);
        let Some(wall) = &self.wall else {
            return row.fill(plain);
        };
        let span = wall.span;
        if y < span.y0 || y >= span.y1 {
            return row.fill(plain);
        }
        let x1 = x0 + row.len() as i32;
        let (a, b) = (span.x0.clamp(x0, x1), span.x1.clamp(x0, x1));
        let (left, rest) = row.split_at_mut((a - x0) as usize);
        let (inside, right) = rest.split_at_mut((b - a) as usize);
        left.fill(plain);
        right.fill(plain);
        let line = &wall.px[wall.ymap[y as usize] as usize * wall.width..][..wall.width];
        for (p, &x) in inside.iter_mut().zip(&wall.xmap[a as usize..]) {
            *p = premultiplied(line[x as usize] + self.k, self.alpha);
        }
    }
}

impl Canvas<'_> {
    /// Like [`Canvas::fill_layered`] with the image showing through everywhere: `background`
    /// and the colors of `rects` are the values added to image pixels ([`Tinted::k`]).
    ///
    /// Writes only inside [`Wall::span`]. Rows taken from the same image row are copied.
    pub(crate) fn wall_layered(
        &mut self,
        wall: Wall<'_>,
        background: u32,
        rects: &[(IRect, u32)],
        row: &mut Vec<u32>,
    ) {
        let stride = self.stride;
        let area = wall.span.intersect(self.region);
        if stride == 0 || area.is_empty() {
            return;
        }
        let w = self.width as i32;
        row.clear();
        row.resize(self.width, 0);
        let (left, right) = (area.x0 as usize, area.x1 as usize);

        let mut y = area.y0;
        while y < area.y1 {
            let end = (rects.iter())
                .flat_map(|(r, _)| [r.y0, r.y1])
                .filter(|&edge| edge > y)
                .fold(area.y1, i32::min);
            row.fill(background);
            for &(r, k) in rects {
                let (a, b) = (r.x0.clamp(0, w) as usize, r.x1.clamp(0, w) as usize);
                if r.y0 <= y && y < r.y1 && a < b {
                    row[a..b].fill(k);
                }
            }
            for line in y..end {
                let at = (line as usize - self.top) * stride;
                let source = wall.ymap[line as usize];
                if line > y && wall.ymap[line as usize - 1] == source {
                    (self.px).copy_within(at - stride + left..at - stride + right, at + left);
                    continue;
                }
                let from = &wall.px[source as usize * wall.width..][..wall.width];
                let to = &mut self.px[at + left..at + right];
                let (xmap, row) = (&wall.xmap[left..right], &row[left..right]);
                for ((p, &x), &k) in to.iter_mut().zip(xmap).zip(row) {
                    *p = from[x as usize] + k;
                }
            }
            y = end;
        }
    }
}
