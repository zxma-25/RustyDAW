use eframe::egui;
use std::collections::HashMap;
use std::path::Path;

fn rasterize_svg(svg_bytes: &[u8], size: u32) -> Vec<u8> {
    let options = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(svg_bytes, &options)
        .expect("SVG must be valid");
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(size, size).expect("icon dimensions must be valid");
    let source_size = tree.size();
    let transform = resvg::tiny_skia::Transform::from_scale(
        size as f32 / source_size.width(),
        size as f32 / source_size.height(),
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    pixmap
        .data()
        .chunks_exact(4)
        .flat_map(|pixel| {
            let alpha = pixel[3] as u16;
            let unpremultiply = |channel: u8| {
                if alpha == 0 {
                    0
                } else {
                    ((channel as u16 * 255 + alpha / 2) / alpha).min(255) as u8
                }
            };
            [
                unpremultiply(pixel[0]),
                unpremultiply(pixel[1]),
                unpremultiply(pixel[2]),
                pixel[3],
            ]
        })
        .collect()
}

fn load_svg_file(name: &str) -> Vec<u8> {
    let path = Path::new("images").join(name);
    std::fs::read(&path).unwrap_or_else(|_| panic!("Failed to load icon: {}", path.display()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconName {
    // Transport
    Play,
    Pause,
    // Views
    Playlist,
    Pattern,
    PianoRoll,
    Mixer,
    // UI
    Browser,
    Settings,
    Add,
    Remove,
    Folder,
    File,
    Audio,
    Midi,
    Plugin,
    ExternalPlugin,
}

impl IconName {
    pub fn filename(&self) -> &'static str {
        match self {
            IconName::Play => "play.svg",
            IconName::Pause => "pause.svg",
            IconName::Playlist => "playlist.svg",
            IconName::Pattern => "pattern.svg",
            IconName::PianoRoll => "piano-roll.svg",
            IconName::Mixer => "mixer.svg",
            IconName::Browser => "browser.svg",
            IconName::Settings => "settings.svg",
            IconName::Add => "add.svg",
            IconName::Remove => "remove.svg",
            IconName::Folder => "folder.svg",
            IconName::File => "file.svg",
            IconName::Audio => "audio.svg",
            IconName::Midi => "midi.svg",
            IconName::Plugin => "plugin.svg",
            IconName::ExternalPlugin => "plugin-external.svg",
        }
    }

    pub fn size(&self) -> u32 {
        match self {
            IconName::Play | IconName::Pause => 20,
            _ => 16,
        }
    }
}

pub struct IconSet {
    textures: HashMap<IconName, egui::TextureHandle>,
}

impl IconSet {
    pub fn new(ctx: &egui::Context) -> Self {
        let mut textures = HashMap::new();

        let icon_names = [
            IconName::Play,
            IconName::Pause,
            IconName::Playlist,
            IconName::Pattern,
            IconName::PianoRoll,
            IconName::Mixer,
            IconName::Browser,
            IconName::Settings,
            IconName::Add,
            IconName::Remove,
            IconName::Folder,
            IconName::File,
            IconName::Audio,
            IconName::Midi,
            IconName::Plugin,
            IconName::ExternalPlugin,
        ];

        for name in icon_names {
            let svg_bytes = load_svg_file(name.filename());
            let size = name.size();
            let rgba = rasterize_svg(&svg_bytes, size);
            let color_image = egui::ColorImage::from_rgba_unmultiplied(
                [size as usize, size as usize],
                &rgba,
            );
            let handle = ctx.load_texture(
                format!("icon-{}", name as u8),
                color_image,
                egui::TextureOptions::LINEAR,
            );
            textures.insert(name, handle);
        }

        Self { textures }
    }

    pub fn get(&self, name: IconName) -> &egui::TextureHandle {
        self.textures.get(&name).expect("icon must exist")
    }

    pub fn show(&self, ui: &mut egui::Ui, name: IconName) {
        let handle = self.get(name);
        let size = name.size() as f32;
        ui.add(egui::Image::new(handle).fit_to_exact_size(egui::vec2(size, size)));
    }
}

pub fn load_all_icons(ctx: &egui::Context) -> IconSet {
    IconSet::new(ctx)
}