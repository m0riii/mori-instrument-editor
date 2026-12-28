#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// ویرایشگر عکس — بک‌اند Rust (Tauri v2)
// دستورهای Rust برای کارهای سنگین پیکسلی: تنظیم نور/رنگ، نویزگیری،
/// تغییر اندازه و تبدیل فرمت. ابزارهای قلمی در فرانت‌اند (Canvas) انجام می‌شوند.

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use image::codecs::bmp::BmpEncoder;
use image::codecs::gif::GifEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::{DynamicImage, ExtendedColorType, GenericImageView, ImageEncoder, ImageFormat, Pixel};
use serde::Serialize;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_dialog::DialogExt;

/// تا وقتی شنوندهٔ رویداد `close-requested` در فرانت‌اند ثبت شده باشد true است.
/// اگر فرانت‌اند نتواند رویداد را بشنود، با دستور `set_close_guard` آن را false
/// می‌کند تا پنجره پشت `prevent_close` گیر نکند.
static CLOSE_GUARD_ENABLED: AtomicBool = AtomicBool::new(true);

// ---------- ابزارهای کمکی ----------

fn decode_data_url(data_url: &str) -> Result<(Vec<u8>, String), String> {
    let parts: Vec<&str> = data_url.splitn(2, ",").collect();
    if parts.len() != 2 {
        return Err("data URL نامعتبر است".to_string());
    }
    let mime = parts[0]
        .trim_start_matches("data:")
        .split(';')
        .next()
        .unwrap_or("image/png")
        .to_string();
    let bytes = B64
        .decode(parts[1].trim())
        .map_err(|e| format!("خطا در decode base64: {e}"))?;
    Ok((bytes, mime))
}

fn encode_png_data_url(img: &DynamicImage) -> Result<String, String> {
    let mut buf = Vec::new();
    img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
        .map_err(|e| format!("خطا در encode PNG: {e}"))?;
    Ok(format!("data:image/png;base64,{}", B64.encode(&buf)))
}

fn clamp(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// پیکسل‌های شفاف را روی زمینهٔ سفید (`#FFFFFF`) می‌نشاند و RGB8 برمی‌گرداند.
/// برای فرمت‌هایی که کانال آلفا ندارند (JPEG/BMP) لازم است؛ وگرنه پیکسل‌های
/// شفاف با `to_rgb8()` سیاه می‌شوند.
fn flatten_alpha_on_white(img: &DynamicImage) -> image::RgbImage {
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    let mut out = image::RgbImage::new(w, h);
    for (dst, src) in out.pixels_mut().zip(rgba.pixels()) {
        let a = src[3] as u32;
        let inv = 255 - a;
        let blend = |c: u32| -> u8 { ((c * a + 255 * inv + 127) / 255) as u8 };
        *dst = image::Rgb([
            blend(src[0] as u32),
            blend(src[1] as u32),
            blend(src[2] as u32),
        ]);
    }
    out
}

fn supported_extension(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif")
}

fn mime_for_extension(ext: &str) -> &'static str {
    match ext {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        _ => "image/png",
    }
}

/// کدگذاری تصویر بر اساس پسوند — منبع واحد حقیقت برای ذخیره و تبدیل فرمت.
fn encode_image_for_extension(img: &DynamicImage, ext: &str) -> Result<Vec<u8>, String> {
    let ext = ext.trim_start_matches('.').to_lowercase();
    let mut buf: Vec<u8> = Vec::new();
    match ext.as_str() {
        "png" => {
            // PNG بی‌اتلاف با کانال آلفای کامل
            let rgba = img.to_rgba8();
            let encoder = PngEncoder::new(&mut buf);
            encoder
                .write_image(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                    ExtendedColorType::Rgba8,
                )
                .map_err(|e| format!("خطا در کدگذاری PNG: {e}"))?;
        }
        "jpg" | "jpeg" => {
            // اول شفافیت را روی سفید بنشان، بعد JPEG با کیفیت ۹۵
            let rgb = flatten_alpha_on_white(img);
            let mut encoder = JpegEncoder::new_with_quality(&mut buf, 95);
            encoder
                .encode(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    ExtendedColorType::Rgb8,
                )
                .map_err(|e| format!("خطا در کدگذاری JPEG: {e}"))?;
        }
        "webp" => {
            // WebP واقعی (VP8L بی‌اتلاف)
            let rgba = img.to_rgba8();
            WebPEncoder::new_lossless(&mut buf)
                .encode(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                    ExtendedColorType::Rgba8,
                )
                .map_err(|e| format!("خطا در کدگذاری WebP: {e}"))?;
        }
        "bmp" => {
            let rgb = flatten_alpha_on_white(img);
            let mut encoder = BmpEncoder::new(&mut buf);
            encoder
                .encode(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    ExtendedColorType::Rgb8,
                )
                .map_err(|e| format!("خطا در کدگذاری BMP: {e}"))?;
        }
        "gif" => {
            let rgba = img.to_rgba8();
            let mut encoder = GifEncoder::new(&mut buf);
            encoder
                .encode(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                    ExtendedColorType::Rgba8,
                )
                .map_err(|e| format!("خطا در کدگذاری GIF: {e}"))?;
        }
        other => {
            return Err(format!(
                "پسوند «.{other}» پشتیبانی نمی‌شود؛ لطفاً یکی از این‌ها را انتخاب کنید: png، jpg، jpeg، webp، bmp، gif"
            ))
        }
    }
    Ok(buf)
}

/// مسیر ذخیره را نرمال می‌کند: پسوند را بدون حساسیت به بزرگی/کوچکی حروف
/// برمی‌دارد؛ اگر پسوندی نبود `.png` اضافه می‌کند؛ پسوند ناشناخته خطای روشن می‌دهد.
fn resolve_save_path(path: &str) -> Result<(String, String), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("مسیر ذخیره نامعتبر است".to_string());
    }
    let p = std::path::PathBuf::from(trimmed);
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.trim().to_lowercase())
        .unwrap_or_default();
    if ext.is_empty() {
        let mut os = p.into_os_string();
        os.push(".png");
        let full = std::path::PathBuf::from(os).to_string_lossy().to_string();
        return Ok((full, "png".to_string()));
    }
    if !supported_extension(&ext) {
        return Err(format!(
            "پسوند «.{ext}» پشتیبانی نمی‌شود؛ لطفاً یکی از این‌ها را انتخاب کنید: png، jpg، jpeg، webp، bmp، gif"
        ));
    }
    Ok((trimmed.to_string(), ext))
}

/// اعمال روشنایی/کنتراست/اشباع/گرما روی هر پیکسل (در محل).
fn pixel_adjust(img: &mut DynamicImage, brightness: f32, contrast: f32, saturation: f32, warmth: f32, hue_deg: f32) {
    let mut rgba = img.to_rgba8();
    let c = (contrast.clamp(-100.0, 100.0)) * 2.55;
    let factor = if (259.0 - c).abs() < 0.01 {
        1.0
    } else {
        (259.0 * (c + 255.0)) / (255.0 * (259.0 - c))
    };
    let sat = 1.0 + saturation.clamp(-100.0, 100.0) / 100.0;
    let add = brightness.clamp(-100.0, 100.0) * 1.27;
    let warm = warmth.clamp(-100.0, 100.0) * 0.6;
    let hue_rad = hue_deg.clamp(-180.0, 180.0).to_radians();
    let (cos_a, sin_a) = (hue_rad.cos(), hue_rad.sin());
    for px in rgba.pixels_mut() {
        let ch = px.channels_mut();
        let (mut r, mut g, mut b) = (ch[0] as f32, ch[1] as f32, ch[2] as f32);
        // روشنایی
        r += add;
        g += add;
        b += add;
        // کنتراست
        r = factor * (r - 128.0) + 128.0;
        g = factor * (g - 128.0) + 128.0;
        b = factor * (b - 128.0) + 128.0;
        // اشباع: ترکیب با خاکستری
        let gray = 0.299 * r + 0.587 * g + 0.114 * b;
        r = gray + (r - gray) * sat;
        g = gray + (g - gray) * sat;
        b = gray + (b - gray) * sat;
        // گرما: قرمز بیشتر / آبی کمتر
        r += warm;
        b -= warm;
        // چرخش رنگ (Hue) با ماتریس استاندارد
        if hue_deg != 0.0 {
            let nr = (0.299 + 0.701 * cos_a + 0.168 * sin_a) * r
                + (0.587 - 0.587 * cos_a + 0.168 * sin_a) * g
                + (0.114 - 0.114 * cos_a - 0.497 * sin_a) * b;
            let ng = (0.299 - 0.299 * cos_a - 0.328 * sin_a) * r
                + (0.587 + 0.413 * cos_a + 0.064 * sin_a) * g
                + (0.114 - 0.114 * cos_a + 0.497 * sin_a) * b;
            let nb = (0.299 - 0.299 * cos_a + 0.559 * sin_a) * r
                + (0.587 - 0.587 * cos_a - 0.330 * sin_a) * g
                + (0.114 + 0.886 * cos_a - 0.168 * sin_a) * b;
            r = nr;
            g = ng;
            b = nb;
        }
        ch[0] = clamp(r);
        ch[1] = clamp(g);
        ch[2] = clamp(b);
    }
    *img = DynamicImage::ImageRgba8(rgba);
}

// ---------- دستورهای Tauri ----------

#[derive(Serialize)]
struct AppInfo {
    name: String,
    version: String,
    engine: String,
}

#[tauri::command]
fn get_app_info() -> AppInfo {
    AppInfo {
        name: "Mori Instrument".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        engine: "Rust + Tauri v2".to_string(),
    }
}

/// پنجره انتخاب عکس (Rust + پلاگین dialog)
#[tauri::command]
async fn open_image_dialog(app: AppHandle) -> Result<Option<String>, String> {
    // در tauri-plugin-dialog 2 متدهای pick_file/save_file/pick_folder فقط
    // نسخه callback دارند و Future نیستند؛ نتیجه را با oneshot برمی‌گردانیم
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .add_filter("تصاویر", &["png", "jpg", "jpeg", "bmp", "gif", "webp"])
        .add_filter("همه فایل‌ها", &["*"])
        .pick_file(move |path| {
            let _ = tx.send(path);
        });
    let file = rx.await.ok().flatten();
    Ok(file.and_then(|p| p.as_path().map(|x| x.to_string_lossy().to_string())))
}

/// پنجره ذخیره عکس
#[tauri::command]
async fn save_image_dialog(app: AppHandle, default_name: String) -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_file_name(&default_name)
        .add_filter("PNG", &["png"])
        .add_filter("JPEG", &["jpg", "jpeg"])
        .add_filter("WebP", &["webp"])
        .add_filter("BMP", &["bmp"])
        .add_filter("GIF", &["gif"])
        .save_file(move |path| {
            let _ = tx.send(path);
        });
    let file = rx.await.ok().flatten();
    Ok(file.and_then(|p| p.as_path().map(|x| x.to_string_lossy().to_string())))
}

/// خواندن فایل عکس از دیسک و برگرداندن data URL
#[tauri::command]
fn read_image_as_data_url(path: String) -> Result<String, String> {
    let p = std::path::Path::new(&path);
    let meta = std::fs::metadata(p).map_err(|e| format!("خواندن فایل ناموفق بود: {e}"))?;
    if meta.is_dir() {
        return Err("این مسیر یک پوشه است، نه فایل عکس".to_string());
    }
    let bytes = std::fs::read(p).map_err(|e| format!("خواندن فایل ناموفق بود: {e}"))?;
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png")
        .to_lowercase();
    let mime = mime_for_extension(&ext);
    Ok(format!("data:{mime};base64,{}", B64.encode(&bytes)))
}

/// ذخیره data URL عکس در مسیر داده‌شده (بدون تبدیل — برای خروجی‌های آمادهٔ PNG)
#[tauri::command]
fn save_image_data_url(path: String, data_url: String) -> Result<(), String> {
    let (bytes, _mime) = decode_data_url(&data_url)?;
    std::fs::write(&path, bytes).map_err(|e| format!("ذخیره فایل ناموفق بود: {e}"))?;
    Ok(())
}

/// ذخیرهٔ نهایی با کدگذاری درست بر اساس پسوند مسیر خروجی (منبع واحد حقیقت).
/// ورودی `data_url` باید PNG بی‌اتلاف ترکیب‌شده باشد تا کدگذاری دوگانهٔ بااتلاف رخ ندهد.
/// مسیر واقعیِ نوشته‌شده را برمی‌گرداند (اگر پسوند نداشت `.png` اضافه می‌شود).
#[tauri::command]
fn save_image_file(path: String, data_url: String) -> Result<String, String> {
    let (final_path, ext) = resolve_save_path(&path)?;
    let (bytes, _mime) = decode_data_url(&data_url)?;
    let img = image::load_from_memory(&bytes)
        .map_err(|e| format!("بارگذاری عکس ناموفق بود: {e}"))?;
    let out = encode_image_for_extension(&img, &ext)?;
    std::fs::write(&final_path, out).map_err(|e| format!("ذخیره فایل ناموفق بود: {e}"))?;
    Ok(final_path)
}

/// تنظیم نور/رنگ/تاری/وضوح با Rust — ورودی و خروجی data URL (PNG)
#[tauri::command]
fn adjust_image(
    data_url: String,
    brightness: f32,
    contrast: f32,
    saturation: f32,
    warmth: f32,
    hue: f32,
    blur: f32,
    sharpen: f32,
) -> Result<String, String> {
    let (bytes, _mime) = decode_data_url(&data_url)?;
    let mut img = image::load_from_memory(&bytes).map_err(|e| format!("بارگذاری عکس ناموفق بود: {e}"))?;
    pixel_adjust(&mut img, brightness, contrast, saturation, warmth, hue);
    if blur > 0.2 {
        let blurred = image::imageops::blur(&img, blur / 4.0);
        img = DynamicImage::ImageRgba8(blurred);
    }
    if sharpen > 0.0 {
        // قدرت اسلایدر (۰ تا ۱۰۰) واقعاً روی شعاع/آستانهٔ unsharp mask اثر بگذارد
        let s = sharpen.clamp(0.0, 100.0) / 100.0;
        let sigma = 0.8 + s * 2.2; // ۰٫۸ تا ۳٫۰
        let threshold = ((1.0 - s) * 8.0).round() as i32; // با قدرت بیشتر، آستانه کمتر
        let sharp = image::imageops::unsharpen(&img, sigma, threshold);
        img = DynamicImage::ImageRgba8(sharp);
    }
    encode_png_data_url(&img)
}

/// نویزگیری (Denoise) با Rust — تاری ملایم گاوسی + حفظ جزئیات با unsharpen خفیف
#[tauri::command]
fn denoise_image(data_url: String, strength: f32) -> Result<String, String> {
    let (bytes, _mime) = decode_data_url(&data_url)?;
    let img = image::load_from_memory(&bytes).map_err(|e| format!("بارگذاری عکس ناموفق بود: {e}"))?;
    let sigma = (strength.clamp(0.0, 100.0) / 100.0) * 1.6 + 0.3;
    let blurred = image::imageops::blur(&img, sigma);
    let mut out = DynamicImage::ImageRgba8(blurred);
    // بازگرداندن کمی وضوح تا عکس «صابونی» نشود
    let sharp = image::imageops::unsharpen(&out, 0.8, 5);
    out = DynamicImage::ImageRgba8(sharp);
    encode_png_data_url(&out)
}

/// روتوش خودکار (Auto Retouch — به سبک Facetune Enhance):
/// سطوح خودکار + صاف کردن پوست + کمی کنتراست و اشباع — یک کلیک
#[tauri::command]
fn auto_retouch_image(data_url: String) -> Result<String, String> {
    let (bytes, _mime) = decode_data_url(&data_url)?;
    let mut img = image::load_from_memory(&bytes).map_err(|e| format!("بارگذاری عکس ناموفق بود: {e}"))?;
    let mut rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    // ۱) سطوح خودکار: برش ۱٪ تاریک‌ترین و روشن‌ترین پیکسل‌ها در هر کانال
    let mut lo = [255u8; 3];
    let mut hi = [0u8; 3];
    for c in 0..3 {
        let mut hist = [0u32; 256];
        for px in rgba.pixels() {
            hist[px.channels()[c] as usize] += 1;
        }
        let total = (w * h) as u32;
        let cut = total / 100;
        let mut acc = 0u32;
        for v in 0..256 {
            acc += hist[v];
            if acc > cut {
                lo[c] = v as u8;
                break;
            }
        }
        acc = 0;
        for v in (0..256).rev() {
            acc += hist[v];
            if acc > cut {
                hi[c] = v as u8;
                break;
            }
        }
    }
    for px in rgba.pixels_mut() {
        let ch = px.channels_mut();
        for c in 0..3 {
            let range = (hi[c] as i32 - lo[c] as i32).max(1);
            ch[c] = (((ch[c] as i32 - lo[c] as i32) * 255) / range).clamp(0, 255) as u8;
        }
    }
    // ۲) صاف کردن پوست: ترکیب با نسخه تار فقط روی پیکسل‌های پوست (YCbCr)
    let blurred = image::imageops::blur(&DynamicImage::ImageRgba8(rgba.clone()), 2.0);
    for (i, px) in rgba.pixels_mut().enumerate() {
        let ch = px.channels_mut();
        let (r, g, b) = (ch[0] as f32, ch[1] as f32, ch[2] as f32);
        let cb = 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b;
        let cr = 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b;
        let is_skin = r > 95.0 && r > g && g > b && (77.0..=127.0).contains(&cb) && (133.0..=173.0).contains(&cr);
        if is_skin {
            let bc = blurred.get_pixel((i as u32) % w, (i as u32) / w).0;
            for c in 0..3 {
                ch[c] = clamp(ch[c] as f32 * 0.35 + bc[c] as f32 * 0.65);
            }
        }
    }
    img = DynamicImage::ImageRgba8(rgba);
    // ۳) کمی کنتراست و اشباع
    pixel_adjust(&mut img, 0.0, 8.0, 12.0, 2.0, 0.0);
    encode_png_data_url(&img)
}

/// تغییر اندازه (Scale / Batch Resize) با Rust — خروجی PNG
#[tauri::command]
fn resize_image_data(data_url: String, width: u32, height: u32) -> Result<String, String> {
    if width == 0 || height == 0 || width > 12000 || height > 12000 {
        return Err("ابعاد نامعتبر است (۱ تا ۱۲۰۰۰)".to_string());
    }
    let (bytes, _mime) = decode_data_url(&data_url)?;
    let img = image::load_from_memory(&bytes).map_err(|e| format!("بارگذاری عکس ناموفق بود: {e}"))?;
    let resized = image::imageops::resize(&img, width, height, image::imageops::FilterType::Lanczos3);
    encode_png_data_url(&DynamicImage::ImageRgba8(resized))
}

/// تبدیل فرمت عکس (png / jpeg / webp / bmp / gif) با Rust
#[tauri::command]
fn convert_image_format(data_url: String, format: String) -> Result<String, String> {
    let (bytes, _mime) = decode_data_url(&data_url)?;
    let img = image::load_from_memory(&bytes).map_err(|e| format!("بارگذاری عکس ناموفق بود: {e}"))?;
    let ext = format.trim_start_matches('.').to_lowercase();
    let out = encode_image_for_extension(&img, &ext)?;
    let mime = mime_for_extension(&ext);
    Ok(format!("data:{mime};base64,{}", B64.encode(&out)))
}

/// تبدیل به GIF تک‌فریم (ذخیره GIF استاتیک)
#[tauri::command]
fn convert_to_gif(data_url: String) -> Result<String, String> {
    let (bytes, _mime) = decode_data_url(&data_url)?;
    let img = image::load_from_memory(&bytes).map_err(|e| format!("بارگذاری عکس ناموفق بود: {e}"))?;
    let out = encode_image_for_extension(&img, "gif")?;
    Ok(format!("data:image/gif;base64,{}", B64.encode(&out)))
}

/// انتخاب پوشه مقصد برای تغییر اندازه گروهی
#[tauri::command]
async fn pick_folder_dialog(app: AppHandle) -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folder(move |path| {
        let _ = tx.send(path);
    });
    let folder = rx.await.ok().flatten();
    Ok(folder.and_then(|p| p.as_path().map(|x| x.to_string_lossy().to_string())))
}

/// ابعاد عکس (برای نمایش در نوار وضعیت)
#[tauri::command]
fn image_dimensions(data_url: String) -> Result<(u32, u32), String> {
    let (bytes, _mime) = decode_data_url(&data_url)?;
    let img = image::load_from_memory(&bytes).map_err(|e| format!("بارگذاری عکس ناموفق بود: {e}"))?;
    Ok(img.dimensions())
}

/// بستن پنجره اصلی — فقط از فرانت‌اند صدا زده می‌شود، بعد از اینکه
/// پرسش ذخیره هنگام خروج جواب داده شد.
/// از `destroy()` استفاده می‌کنیم نه `close()`؛ چون `close()` در Tauri v2
/// دوباره رویداد `CloseRequested` را emit می‌کند و حلقهٔ بی‌پایان می‌سازد.
#[tauri::command]
fn close_window(app: AppHandle) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "پنجره اصلی پیدا نشد".to_string())?;
    window.destroy().map_err(|e| format!("بستن پنجره ناموفق بود: {e}"))
}

/// اگر فرانت‌اند نتواند رویداد `close-requested` را بشنود، این را false
/// می‌کند تا `on_window_event` جلوی بستن پنجره را نگیرد.
#[tauri::command]
fn set_close_guard(enabled: bool) {
    CLOSE_GUARD_ENABLED.store(enabled, Ordering::SeqCst);
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            open_image_dialog,
            save_image_dialog,
            read_image_as_data_url,
            save_image_data_url,
            save_image_file,
            adjust_image,
            denoise_image,
            auto_retouch_image,
            resize_image_data,
            convert_to_gif,
            convert_image_format,
            pick_folder_dialog,
            image_dimensions,
            close_window,
            set_close_guard
        ])
        // هنگام بستن پنجره، اول به فرانت‌اند خبر بده تا اگر تغییر
        // ذخیره‌نشده هست، از کاربر بپرسد؛ فرانت‌اند خودش پنجره را می‌بندد
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if CLOSE_GUARD_ENABLED.load(Ordering::SeqCst) {
                    api.prevent_close();
                    let _ = window.emit("close-requested", ());
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("خطا در اجرای برنامه ویرایشگر عکس");
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};

    fn make_test_png() -> String {
        let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
            ImageBuffer::from_fn(8, 8, |x, y| Rgb([(x * 30) as u8, (y * 30) as u8, 100]));
        let dyn_img = DynamicImage::ImageRgb8(img);
        let mut buf = Vec::new();
        dyn_img
            .write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
            .unwrap();
        format!("data:image/png;base64,{}", B64.encode(&buf))
    }

    /// PNG ۳۲×۳۲ با نیمهٔ چپ کاملاً شفاف و نیمهٔ راست قرمز مات
    fn make_alpha_test_png() -> String {
        let img = image::RgbaImage::from_fn(32, 32, |x, _| {
            if x < 16 {
                image::Rgba([0, 0, 0, 0])
            } else {
                image::Rgba([255, 0, 0, 255])
            }
        });
        let mut buf = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
            .unwrap();
        format!("data:image/png;base64,{}", B64.encode(&buf))
    }

    fn decode_out(data_url: &str) -> DynamicImage {
        let (bytes, _) = decode_data_url(data_url).unwrap();
        image::load_from_memory(&bytes).unwrap()
    }

    #[test]
    fn adjust_brightens_and_keeps_size() {
        let src = make_test_png();
        let out = adjust_image(src.clone(), 50.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0).unwrap();
        let img = decode_out(&out);
        assert_eq!(img.dimensions(), (8, 8));
        assert_ne!(out, src, "روشنایی باید پیکسل‌ها را عوض کند");
    }

    #[test]
    fn adjust_hue_and_blur_do_not_crash() {
        let src = make_test_png();
        let out = adjust_image(src, 0.0, 20.0, 30.0, -20.0, 90.0, 2.0, 50.0).unwrap();
        assert_eq!(decode_out(&out).dimensions(), (8, 8));
    }

    #[test]
    fn sharpen_slider_changes_result() {
        let src = make_test_png();
        let weak = adjust_image(src.clone(), 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 5.0).unwrap();
        let strong = adjust_image(src, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 90.0).unwrap();
        assert_ne!(weak, strong, "قدرت اسلایدر وضوح باید بر نتیجه اثر بگذارد");
    }

    #[test]
    fn denoise_and_resize_work() {
        let src = make_test_png();
        let d = denoise_image(src.clone(), 60.0).unwrap();
        assert_eq!(decode_out(&d).dimensions(), (8, 8));
        let r = resize_image_data(src, 4, 4).unwrap();
        assert_eq!(decode_out(&r).dimensions(), (4, 4));
        assert!(resize_image_data(make_test_png(), 0, 4).is_err());
    }

    #[test]
    fn convert_gif_and_bmp_work() {
        let src = make_test_png();
        let gif = convert_to_gif(src.clone()).unwrap();
        assert!(gif.starts_with("data:image/gif;base64,"));
        let bmp = convert_image_format(src, "bmp".to_string()).unwrap();
        assert!(bmp.starts_with("data:image/bmp;base64,"));
        let (bytes, _) = decode_data_url(&bmp).unwrap();
        assert_eq!(&bytes[0..2], b"BM", "BMP واقعی باید با BM شروع شود");
    }

    #[test]
    fn jpeg_flattens_alpha_onto_white_and_has_jpeg_magic_bytes() {
        let (bytes, _) = decode_data_url(&make_alpha_test_png()).unwrap();
        let img = image::load_from_memory(&bytes).unwrap();
        let jpg = encode_image_for_extension(&img, "jpg").unwrap();
        assert_eq!(&jpg[0..3], &[0xFF, 0xD8, 0xFF], "JPEG باید با FF D8 FF شروع شود");
        let decoded = image::load_from_memory(&jpg).unwrap().to_rgb8();
        // پیکسل قبلاً شفاف (نیمهٔ چپ) باید روی سفید نشسته باشد، نه سیاه
        let white = decoded.get_pixel(4, 4);
        assert!(
            white[0] > 235 && white[1] > 235 && white[2] > 235,
            "پیکسل شفاف باید سفید شود نه سیاه: {:?}",
            white
        );
        // نیمهٔ راست باید قرمز بماند
        let red = decoded.get_pixel(28, 28);
        assert!(
            red[0] > 200 && red[1] < 70 && red[2] < 70,
            "پیکسل قرمز باید قرمز بماند: {:?}",
            red
        );
        // پسوند jpeg هم باید JPEG معتبر بسازد
        let jpeg = encode_image_for_extension(&img, ".JPEG").unwrap();
        assert_eq!(&jpeg[0..3], &[0xFF, 0xD8, 0xFF]);
    }

    #[test]
    fn png_bmp_gif_webp_magic_bytes() {
        let (bytes, _) = decode_data_url(&make_alpha_test_png()).unwrap();
        let img = image::load_from_memory(&bytes).unwrap();
        let png = encode_image_for_extension(&img, "png").unwrap();
        assert_eq!(
            &png[0..8],
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
            "PNG باید امضای PNG داشته باشد"
        );
        let bmp = encode_image_for_extension(&img, "bmp").unwrap();
        assert_eq!(&bmp[0..2], b"BM", "BMP باید با BM شروع شود");
        let gif = encode_image_for_extension(&img, "gif").unwrap();
        assert!(gif.starts_with(b"GIF8"), "GIF باید با GIF8 شروع شود");
        let webp = encode_image_for_extension(&img, "webp").unwrap();
        assert_eq!(&webp[0..4], b"RIFF", "WebP باید RIFF داشته باشد");
        assert_eq!(&webp[8..12], b"WEBP", "WebP باید امضای WEBP داشته باشد");
        // PNG و WebP باید کانال آلفای شفاف را حفظ کنند
        let png_img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(png_img.get_pixel(0, 0)[3], 0, "PNG باید آلفای شفاف را حفظ کند");
    }

    #[test]
    fn save_path_extension_is_resolved_case_insensitively() {
        assert_eq!(
            resolve_save_path("C:/photos/out.JPG").unwrap(),
            ("C:/photos/out.JPG".to_string(), "jpg".to_string())
        );
        let (p, ext) = resolve_save_path("C:/photos/عکس من").unwrap();
        assert_eq!(ext, "png");
        assert!(p.ends_with("عکس من.png"), "پسوند پیش‌فرض png باید اضافه شود: {p}");
        assert!(resolve_save_path("C:/photos/out.xyz").is_err(), "پسوند ناشناخته باید رد شود");
        assert!(resolve_save_path("   ").is_err());
    }

    #[test]
    fn auto_retouch_keeps_size_and_changes_pixels() {
        let src = make_test_png();
        let out = auto_retouch_image(src.clone()).unwrap();
        assert_eq!(decode_out(&out).dimensions(), (8, 8));
        assert_ne!(out, src, "روتوش خودکار باید پیکسل‌ها را عوض کند");
        assert!(auto_retouch_image("not-a-data-url".to_string()).is_err());
    }

    #[test]
    fn invalid_input_is_rejected() {
        assert!(adjust_image("not-a-data-url".to_string(), 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0).is_err());
        assert!(image_dimensions("data:image/png;base64,AAAA".to_string()).is_err());
    }
}
