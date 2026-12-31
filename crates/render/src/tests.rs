//! The card's picture against the emulator's own. These tests are skipped on a
//! computer without a graphics device.

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use borrowdisc_core::gpu::Gpu;

use super::*;

fn block_on<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        std::thread::yield_now();
    }
}

fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&Default::default())).ok()?;
    let limits = wgpu::DeviceDescriptor {
        required_limits: adapter.limits(),
        ..Default::default()
    };
    block_on(adapter.request_device(&limits)).ok()
}

/// The colours of a picture, row by row.
fn read(renderer: &mut Renderer, area: Area) -> (usize, Vec<[u8; 3]>) {
    let (device, queue) = (renderer.device.clone(), renderer.queue.clone());
    let (view, width, height, _) = renderer.present(area);
    let texture = view.texture().clone();
    let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        at(&texture, 0, 0),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: None,
            },
        },
        extent(width, height),
    );
    queue.submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("readable"));
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("finished");
    let bytes = buffer.get_mapped_range(..).expect("mapped");
    let pixels = bytes
        .chunks(row as usize)
        .flat_map(|line| line[..width as usize * 4].chunks(4))
        .map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .collect();
    (width as usize, pixels)
}

fn send(gpu: &mut Gpu, words: &[u32]) {
    for &word in words {
        gpu.gp0(word);
    }
}

fn xy(x: u32, y: u32) -> u32 {
    x | y << 16
}

/// Shapes of every kind inside the top left 128 by 128 pixels.
fn scene(gpu: &mut Gpu) {
    send(gpu, &[0xE300_0000, 0xE400_0000 | 127 | 127 << 10]);
    send(gpu, &[0x0220_2020, xy(0, 0), xy(128, 128)]);
    // Flat, and shaded with dithering.
    send(gpu, &[0x2000_00FF, xy(2, 2), xy(40, 5), xy(7, 45)]);
    send(gpu, &[0xE100_0200]);
    send(
        gpu,
        &[
            0x3800_00FF,
            xy(50, 2),
            0x0000_FF00,
            xy(100, 2),
            0x00FF_0000,
            xy(50, 50),
            0x00FF_FFFF,
            xy(100, 50),
        ],
    );
    // See-through, in all four ways.
    for mode in 0..4 {
        let x = 4 + mode * 20;
        send(gpu, &[0xE100_0000 | mode << 5]);
        send(gpu, &[0x6200_C040, xy(x, 20), xy(16, 16)]);
    }
    // A 4-bit texture with a palette and holes, uploaded past the picture.
    send(
        gpu,
        &[0xA000_0000, xy(0, 300), xy(4, 1), 0x001F_0000, 0x83E0_7C00],
    );
    send(
        gpu,
        &[0xA000_0000, xy(640, 0), xy(2, 2), 0x3210_3210, 0x0123_0123],
    );
    send(gpu, &[0xE100_000A]);
    let clut = (300 << 6) << 16;
    send(gpu, &[0x6500_0000, xy(10, 60), clut, xy(8, 2)]);
    send(
        gpu,
        &[
            0x2C80_8080,
            xy(20, 70),
            clut,
            xy(84, 70),
            0x000A_0008,
            xy(20, 102),
            0x0200,
            xy(84, 102),
            0x0208,
        ],
    );
    // Lines, then a copy of part of the picture.
    send(gpu, &[0x4000_FFFF, xy(0, 110), xy(100, 125)]);
    send(gpu, &[0x8000_0000, xy(0, 0), xy(90, 90), xy(32, 32)]);
    // A shape read back as a texture.
    send(gpu, &[0xE100_0100, 0x6500_0000, xy(100, 60), 0, xy(24, 24)]);
}

fn draw(scale: u32) -> Option<(Gpu, Renderer)> {
    let (device, queue) = device()?;
    let mut renderer = Renderer::new(&device, &queue, scale);
    let mut gpu = Gpu::default();
    gpu.set_recording(true);
    renderer.draw(&gpu.take_commands());
    scene(&mut gpu);
    renderer.draw(&gpu.take_commands());
    Some((gpu, renderer))
}

const PICTURE: Area = Area {
    x: 0,
    y: 0,
    width: 128,
    height: 128,
};

#[test]
fn at_the_console_size_the_card_draws_what_the_emulator_draws() {
    let Some((gpu, mut renderer)) = draw(1) else {
        eprintln!("skipped: no graphics device");
        return;
    };
    let (width, pixels) = read(&mut renderer, PICTURE);
    let mut wrong = Vec::new();
    for (index, color) in pixels.iter().enumerate() {
        let (x, y) = (index % width, index / width);
        let real = gpu.vram_pixel(x, y);
        let real = [0, 5, 10].map(|shift| i32::from((real >> shift) & 31));
        // Mixed and shaded colours may round one step apart.
        if (0..3).any(|n| (i32::from(color[n] >> 3) - real[n]).abs() > 1) {
            wrong.push((x, y, real, color.map(|part| part >> 3)));
        }
    }
    assert!(
        wrong.len() < pixels.len() / 200,
        "{} pixels differ, first: {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(12)]
    );
}

#[test]
fn a_finer_picture_has_finer_edges() {
    let Some((_, mut renderer)) = draw(4) else {
        eprintln!("skipped: no graphics device");
        return;
    };
    let (width, pixels) = read(&mut renderer, PICTURE);
    assert_eq!(width, 512);
    // Real pixels that are not one colour all over: only shapes drawn finer
    // make them.
    let mixed = (0..128 * 128)
        .filter(|&real| {
            let (x, y) = (real % 128 * 4, real / 128 * 4);
            let first = pixels[y * width + x];
            (0..16).any(|n| pixels[(y + n / 4) * width + x + n % 4] != first)
        })
        .count();
    assert!(mixed > 100, "{mixed}");
}
