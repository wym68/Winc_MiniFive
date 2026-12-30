//! Pixel checks of `Renderer::set_background_opacity`.

use std::sync::Arc;

use cpui_render::{Color, Rect, Renderer, Wallpaper, WallpaperFit};

/// A window at `opacity`: nested surfaces, scrolled text under a sticky band, a rounded card
/// and a menu.
fn backed(opacity: Option<f32>, wall: bool, partial: bool) -> Vec<u32> {
    let mut r = Renderer::offscreen(120.0, 80.0, 1.0, Color::hex(0x202020)).unwrap();
    if let Some(opacity) = opacity {
        r.set_transparent(true);
        r.set_background_opacity(Some(opacity));
    }
    if wall {
        let image = Wallpaper::new(1, 1, &[255, 0, 0, 255], 0.5, WallpaperFit::Stretch);
        r.set_wallpaper(image.map(Arc::new));
    }
    let base = [(Rect::new(0.0, 0.0, 40.0, 80.0), Color::hex(0x404040))];
    let paint = |r: &mut Renderer| {
        r.base_next_frame(&base);
        r.draw(|frame| {
            frame.base(&base);
            let page = Color::hex(0x303030);
            frame.surface(Rect::new(40.0, 0.0, 80.0, 80.0), page);
            frame.surface(Rect::new(40.0, 0.0, 80.0, 80.0), page);
            // "Text" that scrolls beneath a sticky band.
            frame.rect(Rect::new(50.0, 0.0, 20.0, 30.0), Color::hex(0xffffff));
            frame.surface(Rect::new(40.0, 0.0, 80.0, 20.0), page);
            frame.round_surface_corners(Rect::new(40.0, 0.0, 80.0, 80.0), 8.0, Color::hex(0x202020));
            frame.rounded(Rect::new(80.0, 40.0, 30.0, 30.0), 6.0, Color::hex(0x505050));
        });
    };
    paint(&mut r);
    if partial {
        for _ in 0..3 {
            r.damage_next_frame(Rect::new(30.0, 5.0, 60.0, 45.0));
            paint(&mut r);
        }
    }
    r.snapshot().unwrap().pixels.clone()
}

#[test]
fn a_backed_window_shows_each_surface_once_and_still_hides_what_it_covers() {
    let at = |px: &[u32], x: usize, y: usize| px[y * 120 + x];
    for wall in [false, true] {
        let solid = backed(None, wall, false);
        for opacity in [0.82f32, 0.0, 1.0] {
            let px = backed(Some(opacity), wall, false);
            let a = (opacity * 255.0).round() as u32;
            // Sidebar, page drawn twice, and the band over the text.
            for (x, y) in [(10, 40), (60, 60), (60, 10)] {
                let (p, s) = (at(&px, x, y), at(&solid, x, y));
                assert_eq!(p >> 24, a, "{opacity} {wall} {x},{y}");
                for shift in [0, 8, 16] {
                    let want = (((s >> shift) & 0xff) * a + 127) / 255;
                    assert_eq!((p >> shift) & 0xff, want, "{opacity} {wall} {x},{y}");
                }
            }
            // The visible text and the menu stay as they are.
            assert_eq!(at(&px, 60, 25), 0xffff_ffff);
            assert_eq!(at(&px, 95, 55), 0xff50_5050);
            assert_eq!(px, backed(Some(opacity), wall, true), "partial {opacity} {wall}");
        }
        assert_eq!(backed(Some(1.0), wall, false), solid);
    }
}
