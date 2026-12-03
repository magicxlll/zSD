use crate::models::{AccountSummary, AppSettings, QuotaBucket, TelemetrySummary};
use chrono::{DateTime, Datelike, Local, NaiveDate};

pub const EINK_WIDTH: usize = 252;
pub const EINK_HEIGHT: usize = 120;
pub const PORTRAIT_W: usize = 120;
pub const PORTRAIT_H: usize = 252;
pub const PLANE_BYTES: usize = (PORTRAIT_W / 8) * PORTRAIT_H; // 15 * 252 = 3780

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum BwrColor {
    White = 0,
    Black = 1,
    Red = 2,
}

#[derive(Debug, Clone)]
pub struct EinkRenderedFrame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
    pub bw_plane: Vec<u8>,
    pub red_plane: Vec<u8>,
    pub signature: String,
}

pub struct EinkCanvas {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<BwrColor>,
}

impl EinkCanvas {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![BwrColor::White; width * height],
        }
    }

    pub fn set_pixel(&mut self, x: i32, y: i32, color: BwrColor) {
        if x < 0 || y < 0 {
            return;
        }
        let ux = x as usize;
        let uy = y as usize;
        if ux < self.width && uy < self.height {
            self.pixels[uy * self.width + ux] = color;
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: BwrColor) {
        for dy in 0..h {
            for dx in 0..w {
                self.set_pixel(x + dx, y + dy, color);
            }
        }
    }

    pub fn draw_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: BwrColor) {
        if w <= 0 || h <= 0 {
            return;
        }
        self.draw_hline(x, y, w, color);
        self.draw_hline(x, y + h - 1, w, color);
        self.draw_vline(x, y, h, color);
        self.draw_vline(x + w - 1, y, h, color);
    }

    pub fn draw_hline(&mut self, x: i32, y: i32, w: i32, color: BwrColor) {
        for dx in 0..w {
            self.set_pixel(x + dx, y, color);
        }
    }

    pub fn draw_vline(&mut self, x: i32, y: i32, h: i32, color: BwrColor) {
        for dy in 0..h {
            self.set_pixel(x, y + dy, color);
        }
    }

    pub fn draw_char(&mut self, x: i32, y: i32, ch: char, scale: i32, color: BwrColor) {
        let s = scale.max(1);
        let glyph = glyph_5x7(ch);
        for (col_idx, bits) in glyph.iter().enumerate() {
            for row in 0..7 {
                if (bits & (1 << row)) != 0 {
                    let px = x + (col_idx as i32) * s;
                    let py = y + (row as i32) * s;
                    if s == 1 {
                        self.set_pixel(px, py, color);
                    } else {
                        self.fill_rect(px, py, s, s, color);
                    }
                }
            }
        }
    }

    pub fn measure_text(&self, text: &str, scale: i32) -> i32 {
        let len = text.chars().count() as i32;
        if len <= 0 {
            return 0;
        }
        let s = scale.max(1);
        len * 6 * s - s
    }

    pub fn draw_text(&mut self, x: i32, y: i32, text: &str, scale: i32, color: BwrColor) {
        let s = scale.max(1);
        let advance = 6 * s;
        for (idx, ch) in text.chars().enumerate() {
            self.draw_char(x + (idx as i32) * advance, y, ch, s, color);
        }
    }

    pub fn draw_text_centered(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        text: &str,
        scale: i32,
        color: BwrColor,
    ) {
        let tw = self.measure_text(text, scale);
        let start_x = x + ((w - tw) / 2);
        self.draw_text(start_x, y, text, scale, color);
    }

    pub fn draw_text_right(
        &mut self,
        x_right: i32,
        y: i32,
        text: &str,
        scale: i32,
        color: BwrColor,
    ) {
        let tw = self.measure_text(text, scale);
        self.draw_text(x_right - tw, y, text, scale, color);
    }

    pub fn draw_progress_bar(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        pct: f64,
        fill_color: BwrColor,
    ) {
        self.fill_rect(x, y, w, h, BwrColor::White);
        self.draw_rect(x, y, w, h, BwrColor::Black);
        let clamped = pct.clamp(0.0, 100.0);
        let inner_w = (w - 2).max(0);
        let fill_w = ((inner_w as f64) * (clamped / 100.0)).round() as i32;
        if fill_w > 0 && h > 2 {
            self.fill_rect(x + 1, y + 1, fill_w.min(inner_w), h - 2, fill_color);
        }
    }
}

/// Convert Vietnamese Unicode characters cleanly to ASCII for crisp 5x7 pixel font rendering.
pub fn fold_vietnamese_to_ascii(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let mapped = match ch {
            'à' | 'á' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ằ' | 'ắ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ầ' | 'ấ'
            | 'ẩ' | 'ẫ' | 'ậ' => 'a',
            'À' | 'Á' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ằ' | 'Ắ' | 'Ẳ' | 'Ẵ' | 'Ặ' | 'Â' | 'Ầ' | 'Ấ'
            | 'Ẩ' | 'Ẫ' | 'Ậ' => 'A',
            'đ' => 'd',
            'Đ' => 'D',
            'è' | 'é' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ề' | 'ế' | 'ể' | 'ễ' | 'ệ' => 'e',
            'È' | 'É' | 'Ẻ' | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ề' | 'Ế' | 'Ể' | 'Ễ' | 'Ệ' => 'E',
            'ì' | 'í' | 'ỉ' | 'ĩ' | 'ị' => 'i',
            'Ì' | 'Í' | 'Ỉ' | 'Ĩ' | 'Ị' => 'I',
            'ò' | 'ó' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ồ' | 'ố' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ờ' | 'ớ'
            | 'ở' | 'ỡ' | 'ợ' => 'o',
            'Ò' | 'Ó' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ồ' | 'Ố' | 'Ổ' | 'Ỗ' | 'Ộ' | 'Ơ' | 'Ờ' | 'Ớ'
            | 'Ở' | 'Ỡ' | 'Ợ' => 'O',
            'ù' | 'ú' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ừ' | 'ứ' | 'ử' | 'ữ' | 'ự' => 'u',
            'Ù' | 'Ú' | 'Ủ' | 'Ũ' | 'Ụ' | 'Ư' | 'Ừ' | 'Ứ' | 'Ử' | 'Ữ' | 'Ự' => 'U',
            'ỳ' | 'ý' | 'ỷ' | 'ỹ' | 'ỵ' => 'y',
            'Ỳ' | 'Ý' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'Y',
            c if c.is_ascii() => c,
            _ => ' ',
        };
        out.push(mapped);
    }
    out
}

fn truncate_ascii(s: &str, max_chars: usize) -> String {
    let folded = fold_vietnamese_to_ascii(s.trim());
    let chars: Vec<char> = folded.chars().collect();
    if chars.len() <= max_chars {
        folded
    } else if max_chars > 2 {
        let mut res: String = chars[..(max_chars - 1)].iter().collect();
        res.push('.');
        res
    } else {
        chars[..max_chars].iter().collect()
    }
}

fn fmt_tok_short(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.1}B", n as f64 / 1_000_000_000.0)
    } else if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.0}K", n as f64 / 1_000.0)
    } else {
        format!("{n}")
    }
}

fn fmt_usd_short(v: f64) -> String {
    if !v.is_finite() || v <= 0.0 {
        "$0.00".to_string()
    } else if v >= 1.0 {
        format!("${v:.2}")
    } else if v >= 0.01 {
        format!("${v:.2}")
    } else {
        format!("${v:.3}")
    }
}

fn fmt_reset_short(iso: Option<&str>) -> String {
    let Some(raw) = iso else {
        return "--".to_string();
    };
    let Ok(dt) = DateTime::parse_from_rfc3339(raw) else {
        return "--".to_string();
    };
    let diff = dt.timestamp() - Local::now().timestamp();
    if diff <= 0 {
        return "RESET NOW".to_string();
    }
    let d = diff / 86400;
    let h = (diff % 86400) / 3600;
    let m = (diff % 3600) / 60;
    if d > 0 {
        format!("R:{d}d{h}h")
    } else if h > 0 {
        format!("R:{h}h{m:02}m")
    } else {
        format!("R:{}m", m.max(1))
    }
}

fn find_quota_bucket<'a>(
    acc: Option<&'a AccountSummary>,
    want_group: &str,
    want_window: &str,
) -> Option<&'a QuotaBucket> {
    let snap = acc?.last_quota.as_ref()?;
    if snap.status != "ok" {
        return None;
    }
    for g in &snap.groups {
        let gl = g.name.to_lowercase();
        let group_ok = match want_group {
            "gemini" => gl.contains("gemini"),
            "claude" => gl.contains("claude") || gl.contains("3p") || gl.contains("anthropic"),
            _ => false,
        };
        if !group_ok {
            continue;
        }
        for b in &g.buckets {
            let w = b.window.to_lowercase();
            let bid = b.id.to_lowercase();
            let win_ok = match want_window {
                "5h" => w == "5h" || bid.contains("5h"),
                "weekly" => w == "weekly" || bid.contains("week") || bid.contains("7d"),
                _ => false,
            };
            if win_ok {
                return Some(b);
            }
        }
    }
    None
}

fn shorten_model_name(raw: Option<&str>) -> String {
    let Some(s) = raw else {
        return "AGY CLI".to_string();
    };
    let clean = s.trim();
    if clean.is_empty() {
        return "AGY CLI".to_string();
    }
    truncate_ascii(&clean.to_uppercase(), 14)
}

#[allow(clippy::too_many_arguments)]
fn draw_quota_column(
    canvas: &mut EinkCanvas,
    x: i32,
    col_w: i32,
    header: &str,
    bucket: Option<&QuotaBucket>,
    fallback_msg: &str,
    sub_line: &str,
    warn_pct: u8,
) {
    let warn_limit = warn_pct as f64;
    if let Some(b) = bucket {
        let pct = b.remaining_pct.clamp(0.0, 100.0);
        let pct_round = pct.round() as i32;
        let is_low = pct <= warn_limit;

        if is_low {
            canvas.fill_rect(x + 2, 18, col_w - 4, 13, BwrColor::Red);
            canvas.draw_text_centered(x, 21, col_w, header, 1, BwrColor::White);
        } else {
            canvas.draw_text_centered(x, 21, col_w, header, 1, BwrColor::Black);
            canvas.draw_hline(x + 6, 30, col_w - 12, BwrColor::Black);
        }

        let pct_str = format!("{pct_round}%");
        let num_color = if is_low { BwrColor::Red } else { BwrColor::Black };
        canvas.draw_text_centered(x, 38, col_w, &pct_str, 2, num_color);

        let bar_color = if is_low { BwrColor::Red } else { BwrColor::Black };
        canvas.draw_progress_bar(x + 6, 61, col_w - 12, 9, pct, bar_color);

        let rst = fmt_reset_short(b.reset_time.as_deref());
        let rst_color = if rst == "RESET NOW" {
            BwrColor::Red
        } else {
            BwrColor::Black
        };
        canvas.draw_text_centered(x, 76, col_w, &rst, 1, rst_color);

        if !sub_line.is_empty() {
            canvas.draw_text_centered(x, 89, col_w, sub_line, 1, BwrColor::Black);
        }
    } else {
        canvas.draw_text_centered(x, 21, col_w, header, 1, BwrColor::Black);
        canvas.draw_hline(x + 6, 30, col_w - 12, BwrColor::Black);
        canvas.draw_text_centered(x, 42, col_w, "--", 2, BwrColor::Black);
        canvas.draw_text_centered(x, 68, col_w, &truncate_ascii(fallback_msg, 12), 1, BwrColor::Black);
        if !sub_line.is_empty() {
            canvas.draw_text_centered(x, 89, col_w, sub_line, 1, BwrColor::Black);
        }
    }
}

/// Pack 252x120 landscape BWR pixel matrix to portrait 120x252 BW + RED bit planes (3780 bytes each).
/// Matches elink-config `DIY-2_13C` rotation: `(x, y) -> (px = y, py = 251 - x)` MSB-first.
pub fn pack_for_213c(pixels: &[u8], flip_180: bool) -> (Vec<u8>, Vec<u8>) {
    let mut bw = vec![0xFFu8; PLANE_BYTES];
    let mut red = vec![0xFFu8; PLANE_BYTES];
    let bytes_per_row = PORTRAIT_W / 8; // 15

    for y in 0..EINK_HEIGHT {
        for x in 0..EINK_WIDTH {
            let sx = if flip_180 { EINK_WIDTH - 1 - x } else { x };
            let sy = if flip_180 { EINK_HEIGHT - 1 - y } else { y };
            let color = pixels.get(sy * EINK_WIDTH + sx).copied().unwrap_or(0);

            let px = y;
            let py = EINK_WIDTH - 1 - x; // 251 - x
            let byte_idx = py * bytes_per_row + (px >> 3);
            let mask = 1u8 << (7 - (px & 7));

            match color {
                1 => {
                    // Black pixel: bw=0, red=1
                    bw[byte_idx] &= !mask;
                }
                2 => {
                    // Red pixel: bw=0, red=0
                    bw[byte_idx] &= !mask;
                    red[byte_idx] &= !mask;
                }
                _ => {
                    // White pixel: bw=1, red=1
                }
            }
        }
    }

    (bw, red)
}

/// Pack 120x252 portrait BWR pixel matrix directly to 252 rows of 15 bytes (3780 bytes each plane).
/// Per elink-config `DIY-2_13C`: portrait orientation (`width == 120, height == 252`) sends rows directly without 90° CCW rotation.
pub fn pack_portrait_for_213c(pixels: &[u8], flip_180: bool) -> (Vec<u8>, Vec<u8>) {
    let mut bw = vec![0xFFu8; PLANE_BYTES];
    let mut red = vec![0xFFu8; PLANE_BYTES];
    let bytes_per_row = PORTRAIT_W / 8; // 15

    for y in 0..PORTRAIT_H {
        for x in 0..PORTRAIT_W {
            let sx = if flip_180 { PORTRAIT_W - 1 - x } else { x };
            let sy = if flip_180 { PORTRAIT_H - 1 - y } else { y };
            let color = pixels.get(sy * PORTRAIT_W + sx).copied().unwrap_or(0);

            let byte_idx = y * bytes_per_row + (x >> 3);
            let mask = 1u8 << (7 - (x & 7));

            match color {
                1 => bw[byte_idx] &= !mask,
                2 => {
                    bw[byte_idx] &= !mask;
                    red[byte_idx] &= !mask;
                }
                _ => {}
            }
        }
    }

    (bw, red)
}

/// Vietnamese Lunar Calendar calculation (Ho Ngoc Duc algorithm, UTC+7).
/// Returns `(lunar_day, lunar_month, is_leap_month)`.
pub fn solar_to_lunar_vn(dd: i32, mm: i32, yy: i32) -> (i32, i32, bool) {
    use std::f64::consts::PI;
    const TZ: f64 = 7.0;

    fn jd_from_date(dd: i32, mm: i32, yy: i32) -> i32 {
        let a = (14 - mm) / 12;
        let y = yy + 4800 - a;
        let m = mm + 12 * a - 3;
        dd + (153 * m + 2) / 5 + 365 * y + y / 4 - y / 100 + y / 400 - 32045
    }

    fn new_moon(k: f64) -> f64 {
        let t = k / 1236.85;
        let t2 = t * t;
        let t3 = t2 * t;
        let dr = PI / 180.0;
        let mut jd1 = 2415020.75933 + 29.53058868 * k + 0.0001178 * t2 - 0.000000155 * t3;
        jd1 += 0.00033 * ((166.56 + 132.87 * t - 0.009173 * t2) * dr).sin();
        let m = 359.2242 + 29.10535608 * k - 0.0000333 * t2 - 0.00000347 * t3;
        let mpr = 306.0253 + 385.81691806 * k + 0.0107306 * t2 + 0.00001236 * t3;
        let f = 21.2964 + 390.67050646 * k - 0.0016528 * t2 - 0.00000239 * t3;
        let mut c1 = (0.1734 - 0.000393 * t) * (m * dr).sin() + 0.0021 * (2.0 * dr * m).sin();
        c1 = c1 - 0.4068 * (mpr * dr).sin() + 0.0161 * (dr * 2.0 * mpr).sin();
        c1 -= 0.0004 * (dr * 3.0 * mpr).sin();
        c1 = c1 + 0.0104 * (dr * 2.0 * f).sin() - 0.0051 * (dr * (m + mpr)).sin();
        c1 = c1 - 0.0074 * (dr * (m - mpr)).sin() + 0.0004 * (dr * (2.0 * f + m)).sin();
        c1 = c1 - 0.0004 * (dr * (2.0 * f - m)).sin() - 0.0006 * (dr * (2.0 * f + mpr)).sin();
        c1 = c1 + 0.0010 * (dr * (2.0 * f - mpr)).sin() + 0.0005 * (dr * (2.0 * mpr + m)).sin();
        let deltat = if t < -11.0 {
            0.001 + 0.000839 * t + 0.0002261 * t2 - 0.00000845 * t3 - 0.000000081 * t * t3
        } else {
            -0.000278 + 0.000265 * t + 0.000262 * t2
        };
        jd1 + c1 - deltat
    }

    fn nm_day(k: i32) -> i32 {
        (new_moon(k as f64) + 0.5 + TZ / 24.0).floor() as i32
    }

    fn sun_long(jdn: f64) -> f64 {
        let t = (jdn - 2451545.0) / 36525.0;
        let t2 = t * t;
        let dr = PI / 180.0;
        let m = 357.52910 + 35999.05030 * t - 0.0001559 * t2 - 0.00000048 * t * t2;
        let l0 = 280.46645 + 36000.76983 * t + 0.0003032 * t2;
        let mut dl = (1.914600 - 0.004817 * t - 0.000014 * t2) * (dr * m).sin();
        dl += (0.019993 - 0.000101 * t) * (dr * 2.0 * m).sin() + 0.000290 * (dr * 3.0 * m).sin();
        let l = (l0 + dl) * dr;
        l - PI * 2.0 * (l / (PI * 2.0)).floor()
    }

    fn sun_sector(d: i32) -> i32 {
        (sun_long(d as f64 - 0.5 - TZ / 24.0) / PI * 6.0).floor() as i32
    }

    fn month11(yy: i32) -> i32 {
        let k = ((jd_from_date(31, 12, yy) - 2415021) as f64 / 29.530588853).floor() as i32;
        let mut nm = nm_day(k);
        if sun_sector(nm) >= 9 {
            nm = nm_day(k - 1);
        }
        nm
    }

    fn leap_offset(a11: i32) -> i32 {
        let k = ((a11 as f64 - 2415021.076998695) / 29.530588853 + 0.5).floor() as i32;
        let mut i = 1;
        let mut arc = sun_sector(nm_day(k + i));
        loop {
            let last = arc;
            i += 1;
            arc = sun_sector(nm_day(k + i));
            if arc == last || i >= 14 {
                break;
            }
        }
        i - 1
    }

    let day_number = jd_from_date(dd, mm, yy);
    let k = ((day_number as f64 - 2415021.076998695) / 29.530588853).floor() as i32;
    let mut month_start = nm_day(k + 1);
    if month_start > day_number {
        month_start = nm_day(k);
    }
    let mut a11 = month11(yy);
    let b11 = if a11 >= month_start {
        let prev_a = month11(yy - 1);
        let prev_b = a11;
        a11 = prev_a;
        prev_b
    } else {
        month11(yy + 1)
    };

    let diff = (month_start - a11) / 29;
    let mut is_leap = false;
    let mut lunar_month = diff + 11;
    if b11 - a11 > 365 {
        let lo = leap_offset(a11);
        if diff >= lo {
            lunar_month = diff + 10;
            if diff == lo {
                is_leap = true;
            }
        }
    }
    if lunar_month > 12 {
        lunar_month -= 12;
    }
    let lunar_day = day_number - month_start + 1;
    (lunar_day, lunar_month, is_leap)
}

#[derive(Clone, Copy)]
enum VnHat {
    None,
    Circumflex, // ^
    Breve,      // ˘
    Horn,       // ư/ơ hook
}

#[derive(Clone, Copy)]
enum VnTone {
    None,
    Acute,  // sắc
    Grave,  // huyền
    Hook,   // hỏi
    Tilde,  // ngã
    Dot,    // nặng
}

fn decompose_vn_char(ch: char) -> (char, VnHat, VnTone, bool) {
    match ch {
        'Â' => ('A', VnHat::Circumflex, VnTone::None, false),
        'â' => ('a', VnHat::Circumflex, VnTone::None, false),
        'ậ' => ('a', VnHat::Circumflex, VnTone::Dot, false),
        'ă' => ('a', VnHat::Breve, VnTone::None, false),
        'ắ' => ('a', VnHat::Breve, VnTone::Acute, false),
        'á' => ('a', VnHat::None, VnTone::Acute, false),
        'à' => ('a', VnHat::None, VnTone::Grave, false),
        'ả' => ('a', VnHat::None, VnTone::Hook, false),
        'ã' => ('a', VnHat::None, VnTone::Tilde, false),
        'ạ' => ('a', VnHat::None, VnTone::Dot, false),
        'Đ' => ('D', VnHat::None, VnTone::None, true),
        'đ' => ('d', VnHat::None, VnTone::None, true),
        'é' => ('e', VnHat::None, VnTone::Acute, false),
        'è' => ('e', VnHat::None, VnTone::Grave, false),
        'ê' => ('e', VnHat::Circumflex, VnTone::None, false),
        'í' => ('i', VnHat::None, VnTone::Acute, false),
        'ì' => ('i', VnHat::None, VnTone::Grave, false),
        'ò' => ('o', VnHat::None, VnTone::Grave, false),
        'ó' => ('o', VnHat::None, VnTone::Acute, false),
        'ơ' => ('o', VnHat::Horn, VnTone::None, false),
        'ú' => ('u', VnHat::None, VnTone::Acute, false),
        'ù' => ('u', VnHat::None, VnTone::Grave, false),
        'ủ' => ('u', VnHat::None, VnTone::Hook, false),
        'ư' => ('u', VnHat::Horn, VnTone::None, false),
        'ứ' => ('u', VnHat::Horn, VnTone::Acute, false),
        'ừ' => ('u', VnHat::Horn, VnTone::Grave, false),
        'ý' => ('y', VnHat::None, VnTone::Acute, false),
        'ỳ' => ('y', VnHat::None, VnTone::Grave, false),
        other => (
            fold_vietnamese_to_ascii(&other.to_string())
                .chars()
                .next()
                .unwrap_or(' '),
            VnHat::None,
            VnTone::None,
            false,
        ),
    }
}

fn draw_vn_char(canvas: &mut EinkCanvas, x: i32, y: i32, ch: char, color: BwrColor) {
    let (base, hat, tone, bar) = decompose_vn_char(ch);
    canvas.draw_char(x, y, base, 1, color);
    if bar {
        canvas.draw_hline(x, y + 3, 4, color);
    }
    let is_lower = base.is_ascii_lowercase();
    let hat_y = if is_lower { y } else { y - 2 };
    match hat {
        VnHat::Circumflex => {
            canvas.set_pixel(x + 2, hat_y - 1, color);
            canvas.set_pixel(x + 1, hat_y, color);
            canvas.set_pixel(x + 3, hat_y, color);
        }
        VnHat::Breve => {
            canvas.set_pixel(x + 1, hat_y - 1, color);
            canvas.set_pixel(x + 2, hat_y, color);
            canvas.set_pixel(x + 3, hat_y - 1, color);
        }
        VnHat::Horn => {
            canvas.set_pixel(x + 5, y + 1, color);
            canvas.set_pixel(x + 5, y + 2, color);
        }
        VnHat::None => {}
    }
    let tone_y = match hat {
        VnHat::Circumflex | VnHat::Breve => hat_y - 2,
        _ => if is_lower { y } else { y - 2 },
    };
    match tone {
        VnTone::Acute => {
            canvas.set_pixel(x + 3, tone_y - 2, color);
            canvas.set_pixel(x + 2, tone_y - 1, color);
        }
        VnTone::Grave => {
            canvas.set_pixel(x + 1, tone_y - 2, color);
            canvas.set_pixel(x + 2, tone_y - 1, color);
        }
        VnTone::Hook => {
            canvas.set_pixel(x + 2, tone_y - 2, color);
            canvas.set_pixel(x + 3, tone_y - 2, color);
            canvas.set_pixel(x + 2, tone_y - 1, color);
        }
        VnTone::Tilde => {
            canvas.set_pixel(x + 1, tone_y - 1, color);
            canvas.set_pixel(x + 2, tone_y - 2, color);
            canvas.set_pixel(x + 3, tone_y - 1, color);
        }
        VnTone::Dot => {
            canvas.set_pixel(x + 2, y + 8, color);
        }
        VnTone::None => {}
    }
}

fn draw_vn_text_centered(
    canvas: &mut EinkCanvas,
    x: i32,
    y: i32,
    w: i32,
    text: &str,
    bold: bool,
    color: BwrColor,
) {
    let adv = if bold { 7 } else { 6 };
    let count = text.chars().count() as i32;
    if count <= 0 {
        return;
    }
    let tw = count * adv - (adv - 5);
    let sx = x + ((w - tw) / 2);
    for (idx, ch) in text.chars().enumerate() {
        let cx = sx + (idx as i32) * adv;
        draw_vn_char(canvas, cx, y, ch, color);
        if bold {
            draw_vn_char(canvas, cx + 1, y, ch, color);
        }
    }
}

/// Crisp 7x11 bold digit bitmaps for giant calendar date readout (scaled 3x -> 21x33 px).
fn big_digit_7x11(d: char) -> [u8; 11] {
    match d {
        '0' => [0x3E, 0x7F, 0x63, 0x63, 0x63, 0x63, 0x63, 0x63, 0x63, 0x7F, 0x3E],
        '1' => [0x1C, 0x3C, 0x7C, 0x1C, 0x1C, 0x1C, 0x1C, 0x1C, 0x1C, 0x7F, 0x7F],
        '2' => [0x3E, 0x7F, 0x63, 0x03, 0x06, 0x1C, 0x38, 0x60, 0x60, 0x7F, 0x7F],
        '3' => [0x3E, 0x7F, 0x63, 0x03, 0x1E, 0x1E, 0x03, 0x03, 0x63, 0x7F, 0x3E],
        '4' => [0x0E, 0x1E, 0x36, 0x66, 0x66, 0x7F, 0x7F, 0x06, 0x06, 0x0F, 0x0F],
        '5' => [0x7F, 0x7F, 0x60, 0x60, 0x7E, 0x7F, 0x03, 0x03, 0x63, 0x7F, 0x3E],
        '6' => [0x3E, 0x7F, 0x60, 0x60, 0x7E, 0x7F, 0x63, 0x63, 0x63, 0x7F, 0x3E],
        '7' => [0x7F, 0x7F, 0x03, 0x06, 0x06, 0x0C, 0x0C, 0x18, 0x18, 0x18, 0x18],
        '8' => [0x3E, 0x7F, 0x63, 0x63, 0x3E, 0x3E, 0x63, 0x63, 0x63, 0x7F, 0x3E],
        '9' => [0x3E, 0x7F, 0x63, 0x63, 0x63, 0x7F, 0x3F, 0x03, 0x03, 0x7F, 0x3E],
        _ => [0; 11],
    }
}

fn draw_big_day_centered(canvas: &mut EinkCanvas, y: i32, day: u32, color: BwrColor) {
    let s = day.to_string();
    let scale = 3;
    let digit_w = 7 * scale; // 21
    let gap = 4;
    let n = s.len() as i32;
    let total_w = n * digit_w + (n - 1).max(0) * gap;
    let start_x = (PORTRAIT_W as i32 - total_w) / 2;

    for (idx, ch) in s.chars().enumerate() {
        let rows = big_digit_7x11(ch);
        let ox = start_x + (idx as i32) * (digit_w + gap);
        for (ry, bits) in rows.iter().enumerate() {
            for col in 0..7 {
                if (bits & (1 << (6 - col))) != 0 {
                    canvas.fill_rect(ox + col * scale, y + (ry as i32) * scale, scale, scale, color);
                }
            }
        }
    }
}

fn draw_battery_widget(canvas: &mut EinkCanvas, batt_mv: Option<u16>, time_fallback: &str) {
    let right_edge = PORTRAIT_W as i32 - 4;
    // White battery outline at (101..115, 5..12) + nub at (115, 7)
    canvas.draw_rect(100, 5, 14, 8, BwrColor::White);
    canvas.fill_rect(114, 7, 2, 4, BwrColor::White);
    let fill_cols = match batt_mv {
        Some(mv) if mv >= 2950 => 10,
        Some(mv) if mv >= 2750 => 7,
        Some(mv) if mv >= 2550 => 4,
        Some(_) => 2,
        None => 8,
    };
    canvas.fill_rect(102, 7, fill_cols, 4, BwrColor::White);
    let label = match batt_mv {
        Some(mv) if mv > 0 => format!("{:.1}v", mv as f64 / 1000.0),
        _ => time_fallback.to_string(),
    };
    canvas.draw_text_right(right_edge - 20, 5, &label, 1, BwrColor::White);
}

fn vn_weekday_name(wd: chrono::Weekday) -> &'static str {
    match wd {
        chrono::Weekday::Mon => "Thứ hai",
        chrono::Weekday::Tue => "Thứ ba",
        chrono::Weekday::Wed => "Thứ tư",
        chrono::Weekday::Thu => "Thứ năm",
        chrono::Weekday::Fri => "Thứ sáu",
        chrono::Weekday::Sat => "Thứ bảy",
        chrono::Weekday::Sun => "Chủ nhật",
    }
}

fn render_portrait_calendar_frame(
    active_account: Option<&AccountSummary>,
    telemetry: &TelemetrySummary,
    settings: &AppSettings,
    batt_mv: Option<u16>,
) -> EinkRenderedFrame {
    let mut canvas = EinkCanvas::new(PORTRAIT_W, PORTRAIT_H);
    let now = Local::now();

    // 1. Top Black Bar (MM-YYYY + battery voltage)
    canvas.fill_rect(0, 0, PORTRAIT_W as i32, 18, BwrColor::Black);
    let month_year = format!("{:02}-{}", now.month(), now.year());
    canvas.draw_text(5, 5, &month_year, 1, BwrColor::White);
    draw_battery_widget(&mut canvas, batt_mv, &now.format("%H:%M").to_string());

    // 2. Giant RED Day Number
    draw_big_day_centered(&mut canvas, 22, now.day(), BwrColor::Red);

    // 3. Bold Vietnamese Weekday + Lunar Date
    draw_vn_text_centered(
        &mut canvas,
        0,
        61,
        PORTRAIT_W as i32,
        vn_weekday_name(now.weekday()),
        true,
        BwrColor::Black,
    );
    let (l_day, l_month, l_leap) =
        solar_to_lunar_vn(now.day() as i32, now.month() as i32, now.year());
    let lunar_str = format!(
        "Âm {}/{:02}{}",
        l_day,
        l_month,
        if l_leap { "n" } else { "" }
    );
    draw_vn_text_centered(&mut canvas, 0, 76, PORTRAIT_W as i32, &lunar_str, false, BwrColor::Black);

    // 4. Compact zSD Usage Summary Box inserted between Lunar date and Monthly Grid (y = 89..142)
    let gem_5h = find_quota_bucket(active_account, "gemini", "5h");
    let gem_7d = find_quota_bucket(active_account, "gemini", "weekly");
    let cld_5h = find_quota_bucket(active_account, "claude", "5h");
    let cld_7d = find_quota_bucket(active_account, "claude", "weekly");
    let warn_pct = settings.eink_warn_pct.clamp(5, 60) as f64;

    let any_low = [gem_5h, gem_7d, cld_5h, cld_7d]
        .into_iter()
        .flatten()
        .any(|b| b.remaining_pct <= warn_pct);

    canvas.draw_hline(
        6,
        89,
        PORTRAIT_W as i32 - 12,
        if any_low { BwrColor::Red } else { BwrColor::Black },
    );

    let acc_label = active_account
        .map(|a| {
            let lbl = a.label.trim();
            if lbl.is_empty() {
                a.email.split('@').next().unwrap_or("ZSD")
            } else {
                lbl
            }
        })
        .unwrap_or("ZSD");
    let sync_err = active_account
        .and_then(|a| a.last_quota.as_ref())
        .is_some_and(|q| q.status == "error");

    canvas.draw_text_centered(
        0,
        93,
        PORTRAIT_W as i32,
        &truncate_ascii(acc_label, 18),
        1,
        if sync_err { BwrColor::Red } else { BwrColor::Black },
    );

    let w_pct_opt = gem_7d.map(|b| b.remaining_pct.clamp(0.0, 100.0));
    let h5_pct_opt = gem_5h.map(|b| b.remaining_pct.clamp(0.0, 100.0));
    let w_seg = match w_pct_opt {
        Some(v) => format!("W:{}%", v.round() as i32),
        None => "W:--".to_string(),
    };
    let sep_seg = " | ";
    let h5_seg = match h5_pct_opt {
        Some(v) => format!("5H:{}%", v.round() as i32),
        None => "5H:--".to_string(),
    };

    let full_w = canvas.measure_text(&format!("{w_seg}{sep_seg}{h5_seg}"), 1);
    let mut cur_x = (PORTRAIT_W as i32 - full_w) / 2;
    let w_color = if w_pct_opt.is_some_and(|v| v <= warn_pct) {
        BwrColor::Red
    } else {
        BwrColor::Black
    };
    let h5_color = if h5_pct_opt.is_some_and(|v| v <= warn_pct) {
        BwrColor::Red
    } else {
        BwrColor::Black
    };
    canvas.draw_text(cur_x, 104, &w_seg, 1, w_color);
    cur_x += canvas.measure_text(&w_seg, 1) + 1;
    canvas.draw_text(cur_x, 104, sep_seg, 1, BwrColor::Black);
    cur_x += canvas.measure_text(sep_seg, 1) + 1;
    canvas.draw_text(cur_x, 104, &h5_seg, 1, h5_color);

    // Side-by-side mini bars for W and 5H
    canvas.draw_progress_bar(
        8,
        115,
        49,
        6,
        w_pct_opt.unwrap_or(0.0),
        w_color,
    );
    canvas.draw_progress_bar(
        63,
        115,
        49,
        6,
        h5_pct_opt.unwrap_or(0.0),
        h5_color,
    );

    let custom_footer = settings.eink_footer_text.trim();
    if !custom_footer.is_empty() {
        canvas.draw_text_centered(
            0,
            125,
            PORTRAIT_W as i32,
            &truncate_ascii(custom_footer, 18),
            1,
            BwrColor::Black,
        );
    } else if let Some(cld) = cld_5h.or(cld_7d) {
        let cld_pct = cld.remaining_pct.clamp(0.0, 100.0);
        let cld_col = if cld_pct <= warn_pct {
            BwrColor::Red
        } else {
            BwrColor::Black
        };
        let cld_txt = format!(
            "CLD:{}% 5H:{}",
            cld_pct.round() as i32,
            fmt_usd_short(telemetry.five_hour_cost_usd)
        );
        canvas.draw_text_centered(0, 125, PORTRAIT_W as i32, &truncate_ascii(&cld_txt, 19), 1, cld_col);
    } else {
        let sub_txt = format!(
            "5H {} C:{}%",
            fmt_usd_short(telemetry.five_hour_cost_usd),
            telemetry.cache_hit_pct.round() as i32
        );
        canvas.draw_text_centered(0, 125, PORTRAIT_W as i32, &truncate_ascii(&sub_txt, 19), 1, BwrColor::Black);
    }

    canvas.draw_hline(6, 136, PORTRAIT_W as i32 - 12, BwrColor::Black);

    // 5. Monthly Calendar Grid (exact Mode 16 geometry, fits 4..6 week rows cleanly inside y = 143..249)
    const CW: i32 = 16;
    const GX: i32 = 4; // 4 + 7*16 = 116 <= 120
    const HEAD_Y: i32 = 144;
    const GRID_Y: i32 = 158;
    const ROW_H: i32 = 15;
    let wd_hdr = ["T2", "T3", "T4", "T5", "T6", "T7", "CN"];
    for (col, lbl) in wd_hdr.iter().enumerate() {
        let col_color = if col >= 5 { BwrColor::Red } else { BwrColor::Black };
        canvas.draw_text_centered(GX + (col as i32) * CW, HEAD_Y, CW, lbl, 1, col_color);
    }
    canvas.draw_hline(GX, HEAD_Y + 10, CW * 7 - 2, BwrColor::Black);

    let first_of_month = NaiveDate::from_ymd_opt(now.year(), now.month(), 1).unwrap_or(now.date_naive());
    let first_col = first_of_month.weekday().num_days_from_monday() as i32; // Mon=0..Sun=6
    let next_month_first = if now.month() == 12 {
        NaiveDate::from_ymd_opt(now.year() + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(now.year(), now.month() + 1, 1)
    }
    .unwrap_or(first_of_month);
    let max_days = next_month_first.signed_duration_since(first_of_month).num_days().max(28) as i32;
    let today_day = now.day() as i32;

    for d in 1..=max_days {
        let idx = first_col + d - 1;
        let col = idx % 7;
        let row = idx / 7;
        let cell_x = GX + col * CW;
        let cell_y = GRID_Y + row * ROW_H;
        let is_today = d == today_day;
        let day_txt = d.to_string();
        if is_today {
            canvas.fill_rect(cell_x + 1, cell_y - 1, CW - 2, 11, BwrColor::Red);
            canvas.draw_text_centered(cell_x, cell_y + 1, CW, &day_txt, 1, BwrColor::White);
        } else {
            canvas.draw_text_centered(cell_x, cell_y + 1, CW, &day_txt, 1, BwrColor::Black);
        }
    }

    let pixels_u8: Vec<u8> = canvas.pixels.iter().map(|c| *c as u8).collect();
    let (bw_plane, red_plane) = pack_portrait_for_213c(&pixels_u8, settings.eink_flip_180);

    let signature = format!(
        "portrait|{}|{}|w:{}|5h:{}|c5:{}|c7:{}|cost:{:.2}|warn:{}|flip:{}|ft:{}",
        now.format("%Y-%m-%d"),
        active_account.map(|a| a.email.as_str()).unwrap_or("-"),
        w_pct_opt.map(|v| v.round() as i32).unwrap_or(-1),
        h5_pct_opt.map(|v| v.round() as i32).unwrap_or(-1),
        cld_5h.map(|b| b.remaining_pct.round() as i32).unwrap_or(-1),
        cld_7d.map(|b| b.remaining_pct.round() as i32).unwrap_or(-1),
        telemetry.five_hour_cost_usd,
        settings.eink_warn_pct,
        u8::from(settings.eink_flip_180),
        custom_footer,
    );

    EinkRenderedFrame {
        width: PORTRAIT_W,
        height: PORTRAIT_H,
        pixels: pixels_u8,
        bw_plane,
        red_plane,
        signature,
    }
}

/// Render zSD active account quota + Agy CLI usage into BWR frame + DIY-2_13C byte planes.
pub fn render_zsd_eink_frame(
    active_account: Option<&AccountSummary>,
    accounts: &[AccountSummary],
    telemetry: &TelemetrySummary,
    settings: &AppSettings,
    batt_mv: Option<u16>,
) -> EinkRenderedFrame {
    if settings.eink_layout != "landscape_dashboard" {
        return render_portrait_calendar_frame(active_account, telemetry, settings, batt_mv);
    }

    let mut canvas = EinkCanvas::new(EINK_WIDTH, EINK_HEIGHT);
    let now = Local::now();

    // 1. Top title bar (Black fill, White crisp text)
    canvas.fill_rect(0, 0, EINK_WIDTH as i32, 15, BwrColor::Black);
    let acc_title = active_account
        .map(|a| {
            let lbl = a.label.trim();
            if lbl.is_empty() {
                a.email.split('@').next().unwrap_or("ZSD AGY")
            } else {
                lbl
            }
        })
        .unwrap_or("ZSD AGY");
    canvas.draw_text(
        4,
        4,
        &truncate_ascii(&acc_title.to_uppercase(), 16),
        1,
        BwrColor::White,
    );
    let time_str = now.format("%d/%m %H:%M").to_string();
    canvas.draw_text_right(EINK_WIDTH as i32 - 4, 4, &time_str, 1, BwrColor::White);

    // 2. Column data extraction
    let gem_5h = find_quota_bucket(active_account, "gemini", "5h");
    let gem_7d = find_quota_bucket(active_account, "gemini", "weekly");
    let cld_5h = find_quota_bucket(active_account, "claude", "5h");
    let cld_7d = find_quota_bucket(active_account, "claude", "weekly");

    let five_h_tok = telemetry.five_hour_input_tokens
        + telemetry.five_hour_cache_read_tokens
        + telemetry.five_hour_output_tokens;
    let week_tok = telemetry.week_input_tokens
        + telemetry.week_cache_read_tokens
        + telemetry.week_output_tokens;

    let col_w = 84; // 84 * 3 = 252 exactly
    let warn_pct = settings.eink_warn_pct.clamp(5, 60);

    // Subtle vertical dividers between the 3 columns
    canvas.draw_vline(84, 16, 87, BwrColor::Black);
    canvas.draw_vline(168, 16, 87, BwrColor::Black);

    let err_hint = active_account
        .and_then(|a| a.last_quota.as_ref())
        .filter(|q| q.status == "error")
        .map(|_| "SYNC ERR")
        .unwrap_or("NO QUOTA");

    // Col 1: Gemini 5H
    let sub_5h = format!("USE:{}", fmt_tok_short(five_h_tok));
    draw_quota_column(
        &mut canvas,
        0,
        col_w,
        "GEM 5H",
        gem_5h,
        err_hint,
        &sub_5h,
        warn_pct,
    );

    // Col 2: Gemini 7D
    let sub_7d = format!("7D:{}", fmt_tok_short(week_tok));
    draw_quota_column(
        &mut canvas,
        84,
        col_w,
        "GEM 7D",
        gem_7d,
        err_hint,
        &sub_7d,
        warn_pct,
    );

    // Col 3: Claude/3P (if available on active account) OR Latest Session Optimum Score
    if let Some(cld_primary) = cld_5h.or(cld_7d) {
        let cld_hdr = if cld_5h.is_some() { "CLD 5H" } else { "CLD 7D" };
        let cld_sub = match (cld_5h, cld_7d) {
            (Some(_), Some(w)) => format!("7D:{}%", w.remaining_pct.round() as i32),
            _ => format!("HIT:{}%", telemetry.cache_hit_pct.round() as i32),
        };
        draw_quota_column(
            &mut canvas,
            168,
            col_w,
            cld_hdr,
            Some(cld_primary),
            "--",
            &cld_sub,
            warn_pct,
        );
    } else if let Some(sess) = telemetry.recent_sessions.first() {
        let opt_score = sess.optimum_score.min(100);
        let is_bad = opt_score < 35;
        if is_bad {
            canvas.fill_rect(170, 18, col_w - 4, 13, BwrColor::Red);
            canvas.draw_text_centered(168, 21, col_w, "OPTIMUM", 1, BwrColor::White);
        } else {
            canvas.draw_text_centered(168, 21, col_w, "OPTIMUM", 1, BwrColor::Black);
            canvas.draw_hline(174, 30, col_w - 12, BwrColor::Black);
        }
        let score_txt = format!("{opt_score}");
        canvas.draw_text_centered(
            168,
            38,
            col_w,
            &score_txt,
            2,
            if is_bad { BwrColor::Red } else { BwrColor::Black },
        );
        let ctx_pct = ((sess.current_context as f64) / 200_000.0 * 100.0).clamp(0.0, 100.0);
        canvas.draw_progress_bar(
            174,
            61,
            col_w - 12,
            9,
            ctx_pct,
            if ctx_pct >= 85.0 { BwrColor::Red } else { BwrColor::Black },
        );
        canvas.draw_text_centered(
            168,
            76,
            col_w,
            &format!("CTX:{}", fmt_tok_short(sess.current_context)),
            1,
            BwrColor::Black,
        );
        canvas.draw_text_centered(
            168,
            89,
            col_w,
            &format!("ST:{}", sess.step_count),
            1,
            BwrColor::Black,
        );
    } else {
        draw_quota_column(
            &mut canvas,
            168,
            col_w,
            "SESSION",
            None,
            "IDLE",
            &format!("{} ACC", accounts.len()),
            warn_pct,
        );
    }

    // 3. Footer bar (y = 104..119)
    canvas.draw_hline(0, 104, EINK_WIDTH as i32, BwrColor::Black);
    let any_crit = [gem_5h, gem_7d, cld_5h, cld_7d]
        .into_iter()
        .flatten()
        .any(|b| b.remaining_pct <= 15.0);

    let custom_footer = settings.eink_footer_text.trim();
    if !custom_footer.is_empty() {
        canvas.draw_text(
            4,
            108,
            &truncate_ascii(custom_footer, 26),
            1,
            BwrColor::Black,
        );
    } else {
        let model_lbl = shorten_model_name(telemetry.agy_active_model.as_deref());
        let left_footer = format!("{model_lbl} {}A", accounts.len());
        canvas.draw_text(4, 108, &truncate_ascii(&left_footer, 20), 1, BwrColor::Black);
    }

    let right_footer = format!(
        "5H {} C:{}%",
        fmt_usd_short(telemetry.five_hour_cost_usd),
        telemetry.cache_hit_pct.round() as i32
    );
    if any_crit {
        let rw = canvas.measure_text(&right_footer, 1);
        canvas.fill_rect(
            EINK_WIDTH as i32 - rw - 6,
            106,
            rw + 5,
            12,
            BwrColor::Red,
        );
        canvas.draw_text_right(EINK_WIDTH as i32 - 3, 108, &right_footer, 1, BwrColor::White);
    } else {
        canvas.draw_text_right(EINK_WIDTH as i32 - 4, 108, &right_footer, 1, BwrColor::Black);
    }

    let pixels_u8: Vec<u8> = canvas.pixels.iter().map(|c| *c as u8).collect();
    let (bw_plane, red_plane) = pack_for_213c(&pixels_u8, settings.eink_flip_180);

    let opt_sig = telemetry
        .recent_sessions
        .first()
        .map(|s| format!("{}:{}:{}", s.optimum_score, s.step_count, s.current_context / 5_000))
        .unwrap_or_default();
    let signature = format!(
        "landscape|{}|g5:{}|g7:{}|c5:{}|c7:{}|5h:{:.2}|tok:{}|w:{}|f:{}|opt:{}|ft:{}",
        active_account.map(|a| a.email.as_str()).unwrap_or("-"),
        gem_5h.map(|b| b.remaining_pct.round() as i32).unwrap_or(-1),
        gem_7d.map(|b| b.remaining_pct.round() as i32).unwrap_or(-1),
        cld_5h.map(|b| b.remaining_pct.round() as i32).unwrap_or(-1),
        cld_7d.map(|b| b.remaining_pct.round() as i32).unwrap_or(-1),
        telemetry.five_hour_cost_usd,
        five_h_tok / 10_000,
        warn_pct,
        u8::from(settings.eink_flip_180),
        opt_sig,
        custom_footer,
    );

    EinkRenderedFrame {
        width: EINK_WIDTH,
        height: EINK_HEIGHT,
        pixels: pixels_u8,
        bw_plane,
        red_plane,
        signature,
    }
}

/// Compact 5x7 ASCII bitmap font (5 columns, LSB = top row, 7 rows).
fn glyph_5x7(ch: char) -> [u8; 5] {
    match ch {
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00],
        '!' => [0x00, 0x00, 0x5F, 0x00, 0x00],
        '"' => [0x00, 0x07, 0x00, 0x07, 0x00],
        '#' => [0x14, 0x7F, 0x14, 0x7F, 0x14],
        '$' => [0x24, 0x2A, 0x7F, 0x2A, 0x12],
        '%' => [0x23, 0x13, 0x08, 0x64, 0x62],
        '&' => [0x36, 0x49, 0x55, 0x22, 0x50],
        '\'' => [0x00, 0x05, 0x03, 0x00, 0x00],
        '(' => [0x00, 0x1C, 0x22, 0x41, 0x00],
        ')' => [0x00, 0x41, 0x22, 0x1C, 0x00],
        '*' => [0x14, 0x08, 0x3E, 0x08, 0x14],
        '+' => [0x08, 0x08, 0x3E, 0x08, 0x08],
        ',' => [0x00, 0x50, 0x30, 0x00, 0x00],
        '-' => [0x08, 0x08, 0x08, 0x08, 0x08],
        '.' => [0x00, 0x60, 0x60, 0x00, 0x00],
        '/' => [0x20, 0x10, 0x08, 0x04, 0x02],
        '0' => [0x3E, 0x51, 0x49, 0x45, 0x3E],
        '1' => [0x00, 0x42, 0x7F, 0x40, 0x00],
        '2' => [0x42, 0x61, 0x51, 0x49, 0x46],
        '3' => [0x21, 0x41, 0x45, 0x4B, 0x31],
        '4' => [0x18, 0x14, 0x12, 0x7F, 0x10],
        '5' => [0x27, 0x45, 0x45, 0x45, 0x39],
        '6' => [0x3C, 0x4A, 0x49, 0x49, 0x30],
        '7' => [0x01, 0x71, 0x09, 0x05, 0x03],
        '8' => [0x36, 0x49, 0x49, 0x49, 0x36],
        '9' => [0x06, 0x49, 0x49, 0x29, 0x1E],
        ':' => [0x00, 0x36, 0x36, 0x00, 0x00],
        ';' => [0x00, 0x56, 0x36, 0x00, 0x00],
        '<' => [0x08, 0x14, 0x22, 0x41, 0x00],
        '=' => [0x14, 0x14, 0x14, 0x14, 0x14],
        '>' => [0x00, 0x41, 0x22, 0x14, 0x08],
        '?' => [0x02, 0x01, 0x51, 0x09, 0x06],
        '@' => [0x32, 0x49, 0x79, 0x41, 0x3E],
        'A' => [0x7E, 0x11, 0x11, 0x11, 0x7E],
        'B' => [0x7F, 0x49, 0x49, 0x49, 0x36],
        'C' => [0x3E, 0x41, 0x41, 0x41, 0x22],
        'D' => [0x7F, 0x41, 0x41, 0x22, 0x1C],
        'E' => [0x7F, 0x49, 0x49, 0x49, 0x41],
        'F' => [0x7F, 0x09, 0x09, 0x09, 0x01],
        'G' => [0x3E, 0x41, 0x49, 0x49, 0x7A],
        'H' => [0x7F, 0x08, 0x08, 0x08, 0x7F],
        'I' => [0x00, 0x41, 0x7F, 0x41, 0x00],
        'J' => [0x20, 0x40, 0x41, 0x3F, 0x01],
        'K' => [0x7F, 0x08, 0x14, 0x22, 0x41],
        'L' => [0x7F, 0x40, 0x40, 0x40, 0x40],
        'M' => [0x7F, 0x02, 0x0C, 0x02, 0x7F],
        'N' => [0x7F, 0x04, 0x08, 0x10, 0x7F],
        'O' => [0x3E, 0x41, 0x41, 0x41, 0x3E],
        'P' => [0x7F, 0x09, 0x09, 0x09, 0x06],
        'Q' => [0x3E, 0x41, 0x51, 0x21, 0x5E],
        'R' => [0x7F, 0x09, 0x19, 0x29, 0x46],
        'S' => [0x46, 0x49, 0x49, 0x49, 0x31],
        'T' => [0x01, 0x01, 0x7F, 0x01, 0x01],
        'U' => [0x3F, 0x40, 0x40, 0x40, 0x3F],
        'V' => [0x1F, 0x20, 0x40, 0x20, 0x1F],
        'W' => [0x3F, 0x40, 0x38, 0x40, 0x3F],
        'X' => [0x63, 0x14, 0x08, 0x14, 0x63],
        'Y' => [0x07, 0x08, 0x70, 0x08, 0x07],
        'Z' => [0x61, 0x51, 0x49, 0x45, 0x43],
        '[' => [0x00, 0x7F, 0x41, 0x41, 0x00],
        '\\' => [0x02, 0x04, 0x08, 0x10, 0x20],
        ']' => [0x00, 0x41, 0x41, 0x7F, 0x00],
        '^' => [0x04, 0x02, 0x01, 0x02, 0x04],
        '_' => [0x40, 0x40, 0x40, 0x40, 0x40],
        '`' => [0x00, 0x01, 0x02, 0x04, 0x00],
        'a' => [0x20, 0x54, 0x54, 0x54, 0x78],
        'b' => [0x7F, 0x48, 0x44, 0x44, 0x38],
        'c' => [0x38, 0x44, 0x44, 0x44, 0x20],
        'd' => [0x38, 0x44, 0x44, 0x48, 0x7F],
        'e' => [0x38, 0x54, 0x54, 0x54, 0x18],
        'f' => [0x08, 0x7E, 0x09, 0x01, 0x02],
        'g' => [0x0C, 0x52, 0x52, 0x52, 0x3E],
        'h' => [0x7F, 0x08, 0x04, 0x04, 0x78],
        'i' => [0x00, 0x44, 0x7D, 0x40, 0x00],
        'j' => [0x20, 0x40, 0x44, 0x3D, 0x00],
        'k' => [0x7F, 0x10, 0x28, 0x44, 0x00],
        'l' => [0x00, 0x41, 0x7F, 0x40, 0x00],
        'm' => [0x7C, 0x04, 0x18, 0x04, 0x78],
        'n' => [0x7C, 0x08, 0x04, 0x04, 0x78],
        'o' => [0x38, 0x44, 0x44, 0x44, 0x38],
        'p' => [0x7C, 0x14, 0x14, 0x14, 0x08],
        'q' => [0x08, 0x14, 0x14, 0x18, 0x7C],
        'r' => [0x7C, 0x08, 0x04, 0x04, 0x08],
        's' => [0x48, 0x54, 0x54, 0x54, 0x20],
        't' => [0x04, 0x3F, 0x44, 0x40, 0x20],
        'u' => [0x3C, 0x40, 0x40, 0x20, 0x7C],
        'v' => [0x1C, 0x20, 0x40, 0x20, 0x1C],
        'w' => [0x3C, 0x40, 0x30, 0x40, 0x3C],
        'x' => [0x44, 0x28, 0x10, 0x28, 0x44],
        'y' => [0x0C, 0x50, 0x50, 0x50, 0x3C],
        'z' => [0x44, 0x64, 0x54, 0x4C, 0x44],
        '{' => [0x00, 0x08, 0x36, 0x41, 0x00],
        '|' => [0x00, 0x00, 0x7F, 0x00, 0x00],
        '}' => [0x00, 0x41, 0x36, 0x08, 0x00],
        '~' => [0x08, 0x04, 0x08, 0x10, 0x08],
        _ => [0x3E, 0x41, 0x55, 0x41, 0x3E],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{QuotaGroup, QuotaSnapshot};

    fn mk_acc(email: &str, gem_5h: f64, gem_7d: f64) -> AccountSummary {
        AccountSummary {
            id: "acc1".to_string(),
            email: email.to_string(),
            label: "meomeo001".to_string(),
            auth_method: "oauth".to_string(),
            color: "cobalt".to_string(),
            is_active: true,
            created_at_ms: 0,
            updated_at_ms: 0,
            last_quota: Some(QuotaSnapshot {
                fetched_at_ms: 0,
                status: "ok".to_string(),
                error: None,
                description: None,
                groups: vec![QuotaGroup {
                    name: "Gemini".to_string(),
                    description: Some(String::new()),
                    buckets: vec![
                        QuotaBucket {
                            id: "gem-5h".to_string(),
                            name: "5H".to_string(),
                            window: "5h".to_string(),
                            remaining_pct: gem_5h,
                            remaining_fraction: gem_5h / 100.0,
                            reset_time: None,
                            description: None,
                        },
                        QuotaBucket {
                            id: "gem-7d".to_string(),
                            name: "weekly".to_string(),
                            window: "weekly".to_string(),
                            remaining_pct: gem_7d,
                            remaining_fraction: gem_7d / 100.0,
                            reset_time: None,
                            description: None,
                        },
                    ],
                }],
            }),
        }
    }

    #[test]
    fn packs_252x120_to_exact_3780_byte_planes_and_rotates_90ccw() {
        let mut pixels = vec![0u8; EINK_WIDTH * EINK_HEIGHT];
        // Landscape (0, 0) = Black -> Portrait (px = 0, py = 251)
        pixels[0] = 1;
        // Landscape (251, 0) = Red -> Portrait (px = 0, py = 0)
        pixels[251] = 2;

        let (bw, red) = pack_for_213c(&pixels, false);
        assert_eq!(bw.len(), PLANE_BYTES);
        assert_eq!(red.len(), PLANE_BYTES);

        // Portrait (px = 0, py = 251) -> byte 251 * 15, bit 7 (0x80): Black -> bw=0, red=1
        let idx_black = 251 * 15;
        assert_eq!(bw[idx_black] & 0x80, 0);
        assert_eq!(red[idx_black] & 0x80, 0x80);

        // Portrait (px = 0, py = 0) -> byte 0, bit 7 (0x80): Red -> bw=0, red=0
        assert_eq!(bw[0] & 0x80, 0);
        assert_eq!(red[0] & 0x80, 0);

        // Flip 180° moves landscape (251, 0) Red to sy=119, sx=0 -> Portrait (px = 119, py = 251)
        let (bw_f, red_f) = pack_for_213c(&pixels, true);
        let idx_flipped_red = 251 * 15 + (119 >> 3);
        let mask_flipped_red = 1u8 << (7 - (119 & 7));
        assert_eq!(bw_f[idx_flipped_red] & mask_flipped_red, 0);
        assert_eq!(red_f[idx_flipped_red] & mask_flipped_red, 0);
    }

    #[test]
    fn folds_vietnamese_diacritics_cleanly() {
        assert_eq!(
            fold_vietnamese_to_ascii("Đồng bộ màn E-Ink Việt Nam"),
            "Dong bo man E-Ink Viet Nam"
        );
    }

    #[test]
    fn renders_active_account_and_changes_signature_on_quota_drop() {
        let acc1 = mk_acc("meomeopro001@gmail.com", 82.0, 74.0);
        let acc2 = mk_acc("meomeopro001@gmail.com", 12.0, 74.0);
        let telemetry = TelemetrySummary {
            five_hour_input_tokens: 120_000,
            five_hour_cost_usd: 0.42,
            cache_hit_pct: 91.2,
            agy_active_model: Some("gemini-4-neon".to_string()),
            ..Default::default()
        };
        let settings_land = AppSettings {
            eink_layout: "landscape_dashboard".to_string(),
            ..AppSettings::default()
        };

        let f1 = render_zsd_eink_frame(Some(&acc1), &[acc1.clone()], &telemetry, &settings_land, None);
        let f2 = render_zsd_eink_frame(Some(&acc2), &[acc2.clone()], &telemetry, &settings_land, None);

        assert_eq!(f1.pixels.len(), EINK_WIDTH * EINK_HEIGHT);
        assert_eq!(f1.bw_plane.len(), PLANE_BYTES);
        assert_eq!(f1.red_plane.len(), PLANE_BYTES);
        assert_ne!(f1.signature, f2.signature);
        // Low quota (12% <= 25%) introduces Red pixels on frame 2
        assert!(f2.pixels.iter().filter(|&&p| p == 2).count() > 200);
    }

    #[test]
    fn computes_vietnamese_lunar_date_for_2026_12_03() {
        // Matches user's DIY-2_13C screenshot: 2026-12-03 = Âm 25/10
        assert_eq!(solar_to_lunar_vn(3, 12, 2026), (25, 10, false));
    }

    #[test]
    fn packs_portrait_120x252_without_rotation_to_3780_bytes() {
        let mut pixels = vec![0u8; PORTRAIT_W * PORTRAIT_H];
        // Top-left (0, 0) = Black -> byte 0 bit 7 (0x80)
        pixels[0] = 1;
        // Bottom-right (119, 251) = Red -> last byte bit 0 (0x01)
        pixels[PORTRAIT_H * PORTRAIT_W - 1] = 2;

        let (bw, red) = pack_portrait_for_213c(&pixels, false);
        assert_eq!(bw.len(), PLANE_BYTES);
        assert_eq!(red.len(), PLANE_BYTES);
        assert_eq!(bw[0] & 0x80, 0);
        assert_eq!(red[0] & 0x80, 0x80);
        assert_eq!(bw[PLANE_BYTES - 1] & 0x01, 0);
        assert_eq!(red[PLANE_BYTES - 1] & 0x01, 0);

        // 180-deg flip swaps top-left Black with bottom-right Red
        let (bw_f, red_f) = pack_portrait_for_213c(&pixels, true);
        assert_eq!(bw_f[0] & 0x80, 0);
        assert_eq!(red_f[0] & 0x80, 0);
        assert_eq!(bw_f[PLANE_BYTES - 1] & 0x01, 0);
        assert_eq!(red_f[PLANE_BYTES - 1] & 0x01, 0x01);
    }

    #[test]
    fn renders_portrait_calendar_with_compact_usage_summary() {
        let acc = mk_acc("meomeopro001@gmail.com", 49.0, 74.0);
        let telemetry = TelemetrySummary {
            five_hour_cost_usd: 0.18,
            cache_hit_pct: 91.0,
            ..Default::default()
        };
        let settings = AppSettings::default(); // default is "portrait_calendar"
        let frame = render_zsd_eink_frame(Some(&acc), &[acc.clone()], &telemetry, &settings, Some(3100));
        assert_eq!(frame.width, PORTRAIT_W);
        assert_eq!(frame.height, PORTRAIT_H);
        assert_eq!(frame.pixels.len(), PORTRAIT_W * PORTRAIT_H);
        assert_eq!(frame.bw_plane.len(), PLANE_BYTES);
        assert_eq!(frame.red_plane.len(), PLANE_BYTES);
        assert!(frame.signature.starts_with("portrait|"));
    }
}
