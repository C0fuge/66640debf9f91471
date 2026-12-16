use gtk::{
    cairo::{Context, FontSlant, FontWeight, Format, ImageSurface},
    gdk::{
        gdk_pixbuf::{Colorspace, Pixbuf},
        prelude::GdkContextExt,
    },
};
use std::f64::consts::FRAC_PI_2;
use tauri::image::Image;

pub(crate) fn render(icon: &Image<'_>, count: u64) -> Option<Image<'static>> {
    let width = i32::try_from(icon.width()).ok()?;
    let height = i32::try_from(icon.height()).ok()?;
    let mut surface = ImageSurface::create(Format::ARgb32, width, height).ok()?;
    {
        let context = Context::new(&surface).ok()?;
        let image = Pixbuf::from_mut_slice(
            icon.rgba().to_vec(),
            Colorspace::Rgb,
            true,
            8,
            width,
            height,
            width * 4,
        );
        context.set_source_pixbuf(&image, 0.0, 0.0);
        context.paint().ok()?;

        let label = if count > 99 {
            String::from("99+")
        } else {
            count.to_string()
        };
        let scale = f64::from(width.min(height)) / 128.0;
        context.translate(f64::from(width), f64::from(height));
        context.scale(scale, scale);
        context.select_font_face("Sans", FontSlant::Normal, FontWeight::Bold);
        context.set_font_size(if count > 99 { 32.0 } else { 42.0 });
        let text = context.text_extents(&label).ok()?;
        let badge_width = (text.width() + 20.0).max(52.0);
        let x = -badge_width - 5.0;
        let y = -57.0;
        let radius = 26.0;
        context.arc(
            x + badge_width - radius,
            y + radius,
            radius,
            -FRAC_PI_2,
            FRAC_PI_2,
        );
        context.arc(x + radius, y + radius, radius, FRAC_PI_2, 3.0 * FRAC_PI_2);
        context.close_path();
        context.set_source_rgb(1.0, 1.0, 1.0);
        context.set_line_width(5.0);
        context.stroke_preserve().ok()?;
        context.set_source_rgb(0.91, 0.35, 0.31);
        context.fill().ok()?;
        context.set_source_rgb(1.0, 1.0, 1.0);
        context.move_to(
            x + (badge_width - text.width()) / 2.0 - text.x_bearing(),
            y + radius - text.height() / 2.0 - text.y_bearing(),
        );
        context.show_text(&label).ok()?;
    }

    // Cairo image data uses native-endian, premultiplied ARGB.
    let stride = surface.stride() as usize;
    let pixels = surface.data().ok()?;
    let mut rgba = Vec::with_capacity(icon.rgba().len());
    for row in pixels.chunks_exact(stride) {
        for pixel in row[..width as usize * 4].chunks_exact(4) {
            let [a, r, g, b] = u32::from_ne_bytes(pixel.try_into().ok()?).to_be_bytes();
            let expand = |channel: u8| {
                if a == 0 {
                    0
                } else {
                    (u16::from(channel) * 255 / u16::from(a)) as u8
                }
            };
            rgba.extend([expand(r), expand(g), expand(b), a]);
        }
    }
    Some(Image::new_owned(rgba, icon.width(), icon.height()))
}
