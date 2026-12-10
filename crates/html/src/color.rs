//! GPUI-independent colour conversion. HSL/RGB conversions match GPUI's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsla { pub h: f32, pub s: f32, pub l: f32, pub a: f32 }

#[derive(Clone, Copy)]
pub struct Rgba { pub r: f32, pub g: f32, pub b: f32, pub a: f32 }

impl Hsla {
    pub fn to_rgb(self) -> Rgba { self.into() }
}

pub fn hex(rgb: u32) -> Hsla { rgbaf((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 1.) }

pub fn rgbaf(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba { r: r as f32 / 255., g: g as f32 / 255., b: b as f32 / 255., a }.into()
}

impl From<Hsla> for Rgba {
    fn from(color: Hsla) -> Self {
        let h = color.h;
        let s = color.s;
        let l = color.l;

        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let x = c * (1.0 - ((h * 6.0) % 2.0 - 1.0).abs());
        let m = l - c / 2.0;
        let cm = c + m;
        let xm = x + m;

        let (r, g, b) = match (h * 6.0).floor() as i32 {
            0 | 6 => (cm, xm, m),
            1 => (xm, cm, m),
            2 => (m, cm, xm),
            3 => (m, xm, cm),
            4 => (xm, m, cm),
            _ => (cm, m, xm),
        };

        Rgba {
            r: r.clamp(0., 1.),
            g: g.clamp(0., 1.),
            b: b.clamp(0., 1.),
            a: color.a,
        }
    }
}

impl From<Rgba> for Hsla {
    fn from(color: Rgba) -> Self {
        let r = color.r;
        let g = color.g;
        let b = color.b;

        let max = r.max(g.max(b));
        let min = r.min(g.min(b));
        let delta = max - min;

        let l = (max + min) / 2.0;
        let s = if l == 0.0 || l == 1.0 {
            0.0
        } else if l < 0.5 {
            delta / (2.0 * l)
        } else {
            delta / (2.0 - 2.0 * l)
        };

        let h = if delta == 0.0 {
            0.0
        } else if max == r {
            ((g - b) / delta).rem_euclid(6.0) / 6.0
        } else if max == g {
            ((b - r) / delta + 2.0) / 6.0
        } else {
            ((r - g) / delta + 4.0) / 6.0
        };

        Hsla {
            h,
            s,
            l,
            a: color.a,
        }
    }
}

/// Lightness mirrored in OKLab: white → L 0.23 (the page, #1c1c1c), the
/// text (L 0.25) → L 0.91, black → white. Chroma and hue are kept; vivid
/// colours (chroma ≥ 0.14) keep their own lightness within 0.62–0.86, pale
/// ones follow the mirror, with a smooth blend between.
pub fn to_dark(c: Hsla) -> Hsla {
    let Rgba { r, g, b, a } = Rgba::from(c);
    let [ll, oa, ob] = oklab(r, g, b);
    let chroma = (oa * oa + ob * ob).sqrt();
    let mirror = (1.137 - 0.907 * ll).clamp(0., 1.);
    let t = ((chroma - 0.04) / 0.10).clamp(0., 1.);
    let t = t * t * (3. - 2. * t);
    let l2 = mirror + (ll.clamp(0.62, 0.86) - mirror) * t;
    srgb(l2, oa, ob, a)
}

/// WCAG relative luminance of an opaque colour.
fn luminance(c: Hsla) -> f32 {
    let Rgba { r, g, b, .. } = Rgba::from(c);
    let ch = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
}

/// Text in colour (a link, a font colour, a list marker) on the dark page, lifted until it reads:
/// vivid colours keep their own lightness in `to_dark`, which leaves a link blue or a red at about
/// 4:1 on the page; this raises the OKLab lightness (hue and chroma kept) until the colour is `min`
/// times the page's contrast (4.5 for text, 3 for marks). The light look and colours that already
/// read are unchanged.
pub fn lift(c: Hsla, min: f32) -> Hsla {
    let pc = Rgba::from(to_dark(hex(0xffffff)));
    let page = luminance(pc.into());
    // a translucent colour (Obsidian's faint greys) reads as what it makes over the page
    let Rgba { r, g, b, a } = Rgba::from(c);
    let over = |v: f32, p: f32| p + (v - p) * a;
    let c: Hsla = Rgba { r: over(r, pc.r), g: over(g, pc.g), b: over(b, pc.b), a: 1. }.into();
    let reads = |x: Hsla, m: f32| (luminance(x) + 0.05) / (page + 0.05) >= m;
    if reads(c, min) { return c }
    // lifted past `min`: antialiased strokes and 1px edges read about a tenth below their colour
    let min = min * 1.15;
    let reads = |x: Hsla| reads(x, min);
    let Rgba { r, g, b, a } = Rgba::from(c);
    let [l, oa, ob] = oklab(r, g, b);
    let mut up = l;
    while up < 0.98 {
        up = (up + 0.01).min(0.98);
        let x = srgb(up, oa, ob, a);
        if reads(x) { return x }
    }
    srgb(0.98, oa, ob, a)
}

/// WCAG contrast of two opaque colours.
fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

// sRGB ⇄ OKLab with Björn Ottosson's matrices, kept digit for digit.
#[allow(clippy::excessive_precision)]
fn oklab(r: f32, g: f32, b: f32) -> [f32; 3] {
    let lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let (r, g, b) = (lin(r), lin(g), lin(b));
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s, 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s, 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s]
}
/// OKLab → linear sRGB (unclamped: out of [0, 1] means out of gamut).
#[allow(clippy::excessive_precision)]
fn lrgb(l: f32, oa: f32, ob: f32) -> [f32; 3] {
    let l_ = l + 0.3963377774 * oa + 0.2158037573 * ob;
    let m_ = l - 0.1055613458 * oa - 0.0638541728 * ob;
    let s_ = l - 0.0894841775 * oa - 1.2914855480 * ob;
    let (l_, m_, s_) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    [4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_, -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_, -0.0041960863 * l_ - 0.7034186147 * m_ + 1.7076147010 * s_]
}
fn srgb(l: f32, oa: f32, ob: f32, a: f32) -> Hsla {
    let [r, g, b] = lrgb(l, oa, ob);
    let enc = |v: f32| { let v = v.clamp(0., 1.); if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1. / 2.4) - 0.055 } };
    Rgba { r: enc(r), g: enc(g), b: enc(b), a }.into()
}


pub fn mark(c: Hsla) -> Hsla {
    let Rgba { r, g, b, a } = Rgba::from(c);
    let Rgba { r: pr, g: pg, b: pb, .. } = Rgba::from(to_dark(hex(0xffffff)));
    let ink = to_dark(hex(0x1f2225));
    let at = |k: f32| -> Hsla { let m = |v: f32, p: f32| p + (v - p) * k; Rgba { r: m(r, pr), g: m(g, pg), b: m(b, pb), a: 1. }.into() };
    // the most hue the ink still reads on
    let mut most = 0.8;
    while most > 0.1 && contrast(ink, at(most)) < 4.5 * 1.1 { most -= 0.02; }
    let strong = a > 0.5;
    let k = if strong { most } else { (most * 0.5).max(0.12) };
    at(k)
}

/// The palette on the ramp names the code was written against
/// (`N*` neutrals, `B*` accent, `R*` / `O*` reds and oranges), so every
/// `craft::N300` still means "border", `N600` "secondary text" and so on.
/// Neutrals are measured greys; `B*` is built around the accent
/// (#3A85F7); `R*` / `O*` are Tailwind v4 ramps.
#[allow(dead_code)]
pub mod craft {
    pub const N00: u32 = 0xffffff;
    /// Code block fill.
    pub const N50: u32 = 0xfbfbfb;
    /// Popover / quick-entry body.
    pub const N100: u32 = 0xf7f7f7;
    /// Inactive chrome.
    pub const N200: u32 = 0xf1f2f3;
    /// Code block border, card hairlines (opaque on white).
    pub const N300: u32 = 0xeaebeb;
    /// Selected sidebar row, opaque.
    pub const N350: u32 = 0xdedfe0;
    pub const N400: u32 = 0xc9cacb;
    /// Quaternary text, inactive glyphs.
    pub const N500: u32 = 0x9c9fa0;
    /// Secondary text (dates, meta).
    pub const N600: u32 = 0x737477;
    pub const N650: u32 = 0x5d6064;
    /// Sidebar rows (text at 85% on the sidebar).
    pub const N700: u32 = 0x3f4143;
    /// Toolbar glyphs.
    pub const N800: u32 = 0x303335;
    /// Text (`.page` color).
    pub const N900: u32 = 0x1f2225;
    pub const N950: u32 = 0x141517;
    pub const N1000: u32 = 0x000000;
    pub const B50: u32 = 0xf0f5fe;
    pub const B100: u32 = 0xe3edfd;
    pub const B200: u32 = 0xc6dafc;
    pub const B300: u32 = 0x9cc0fa;
    pub const B350: u32 = 0x80aef9;
    pub const B400: u32 = 0x5d99f8;
    /// The accent: caret, primary button, menu highlight.
    pub const B500: u32 = 0x3a85f7;
    pub const B600: u32 = 0x2f74e0;
    pub const B700: u32 = 0x2660c0;
    pub const B800: u32 = 0x1d4b96;
    pub const B900: u32 = 0x14356a;
    pub const R50: u32 = 0xfef2f2;
    pub const R100: u32 = 0xffe2e2;
    pub const R200: u32 = 0xffc9c9;
    pub const R300: u32 = 0xffa2a2;
    pub const R350: u32 = 0xff6467;
    pub const R400: u32 = 0xfb2c36;
    pub const R500: u32 = 0xe7000b;
    pub const R600: u32 = 0xc10007;
    pub const R700: u32 = 0x9f0712;
    pub const R800: u32 = 0x82181a;
    pub const R900: u32 = 0x460809;
    pub const O50: u32 = 0xfff7ed;
    pub const O100: u32 = 0xffedd4;
    pub const O200: u32 = 0xffd6a8;
    pub const O300: u32 = 0xffb86a;
    pub const O350: u32 = 0xff8904;
    pub const O400: u32 = 0xff6900;
    pub const O500: u32 = 0xf54900;
    pub const O600: u32 = 0xca3500;
    pub const O700: u32 = 0x9f2d00;
    pub const O800: u32 = 0x7e2a0c;
    pub const O900: u32 = 0x441306;

    /// The secondary accents some controls use (dialog buttons, countdown,
    /// focus rings, success): one accent family and a green.
    pub mod old {
        pub const B50: u32 = 0xf0f5fe;
        pub const B100: u32 = 0xe3edfd;
        pub const B200: u32 = 0xc6dafc;
        pub const B300: u32 = 0x9cc0fa;
        pub const B400: u32 = 0x5d99f8;
        pub const B500: u32 = 0x3a85f7;
        pub const B600: u32 = 0x2f74e0;
        pub const B700: u32 = 0x2660c0;
        pub const G500: u32 = 0x00c950;
        pub const O500: u32 = 0xfe9a00;
    }

    /// Window surfaces (measured on the key window).
    /// The sunken surface: the sidebar material, here the whole window
    /// behind the note.
    pub const WINDOW: u32 = 0xeff0f1;
    /// The chrome between floating panels.
    pub const CHROME: u32 = 0xe6e7e8;
}
