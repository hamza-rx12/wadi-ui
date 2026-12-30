//! Compares a picture with a stored one. With `WADI_UI_UPDATE=1` it stores the picture instead.

use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};

use wadi_ui::Picture;

fn read(path: &Path) -> (u32, u32, Vec<u8>) {
    let file = File::open(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut reader = png::Decoder::new(BufReader::new(file)).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    (info.width, info.height, pixels)
}

/// PNG files hold colours without alpha multiplied in, so that they look right when opened.
fn png_pixels(picture: Picture<'_>) -> Vec<u8> {
    let mut pixels = picture.pixels.to_vec();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        for color in &mut pixel[..3] {
            let divided = (u32::from(*color) * 255 + alpha / 2).checked_div(alpha);
            *color = divided.unwrap_or(0).min(255) as u8;
        }
    }
    pixels
}

fn write(path: &Path, picture: Picture<'_>) {
    let file = BufWriter::new(File::create(path).unwrap());
    let mut encoder = png::Encoder::new(file, picture.width, picture.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&png_pixels(picture)).unwrap();
}

pub fn assert_is_stored(name: &str, picture: Picture<'_>) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/references");
    let stored = folder.join(format!("{name}.png"));
    if std::env::var_os("WADI_UI_UPDATE").is_some() {
        write(&stored, picture);
        return;
    }
    let (width, height, pixels) = read(&stored);
    let same_size = (width, height) == (picture.width, picture.height);
    let actual = png_pixels(picture);
    let pairs = pixels.chunks(4).zip(actual.chunks(4));
    let different = pairs.filter(|(a, b)| a != b).count();
    if !same_size || different > 0 {
        let actual = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.png"));
        write(&actual, picture);
        panic!(
            "{different} pixels differ from {}, see {}",
            stored.display(),
            actual.display()
        );
    }
}
