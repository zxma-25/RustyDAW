use eframe::egui;
use std::collections::HashMap;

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

fn load_svg_file(name: IconName) -> &'static [u8] {
    match name {
        IconName::Play => include_bytes!("../../images/play.svg"),
        IconName::Pause => include_bytes!("../../images/pause.svg"),
        IconName::Stop => include_bytes!("../../images/stop.svg"),
        IconName::Metronome => include_bytes!("../../images/metronome.svg"),
        IconName::Volume => include_bytes!("../../images/volume.svg"),
        IconName::KeyboardShortcuts => include_bytes!("../../images/keyboard-shortcuts.svg"),
        IconName::KeyMappingEnabled => include_bytes!("../../images/key-mapping-enabled.svg"),
        IconName::KeyMappingDisabled => include_bytes!("../../images/key-mapping-disabled.svg"),
        IconName::MidiRecordEnabled => include_bytes!("../../images/midi-record-enabled.svg"),
        IconName::MidiRecordDisabled => include_bytes!("../../images/midi-record-disabled.svg"),
        IconName::Updates => include_bytes!("../../images/updates.svg"),
        IconName::Playlist => include_bytes!("../../images/playlist.svg"),
        IconName::Pattern => include_bytes!("../../images/pattern.svg"),
        IconName::PianoRoll => include_bytes!("../../images/piano-roll.svg"),
        IconName::Mixer => include_bytes!("../../images/mixer.svg"),
        IconName::Browser => include_bytes!("../../images/browser.svg"),
        IconName::Settings => include_bytes!("../../images/settings.svg"),
        IconName::Add => include_bytes!("../../images/add.svg"),
        IconName::AddPatternClip => include_bytes!("../../images/add-pattern-clip.svg"),
        IconName::AddPlaylistLane => include_bytes!("../../images/add-playlist-lane.svg"),
        IconName::Remove => include_bytes!("../../images/remove.svg"),
        IconName::BrowserCollapse => include_bytes!("../../images/browser-collapse.svg"),
        IconName::BrowserExpand => include_bytes!("../../images/browser-expand.svg"),
        IconName::Quantize => include_bytes!("../../images/quantize.svg"),
        IconName::ZoomIn => include_bytes!("../../images/zoom-in.svg"),
        IconName::ZoomOut => include_bytes!("../../images/zoom-out.svg"),
        IconName::Folder => include_bytes!("../../images/folder.svg"),
        IconName::OpenFolder => include_bytes!("../../images/open-folder.svg"),
        IconName::ScanPlugins => include_bytes!("../../images/scan-plugins.svg"),
        IconName::File => include_bytes!("../../images/file.svg"),
        IconName::Audio => include_bytes!("../../images/audio.svg"),
        IconName::Midi => include_bytes!("../../images/midi.svg"),
        IconName::Plugin => include_bytes!("../../images/plugin.svg"),
        IconName::ExternalPlugin => include_bytes!("../../images/plugin-external.svg"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconName {
    // Transport
    Play,
    Pause,
    Stop,
    Metronome,
    Volume,
    KeyboardShortcuts,
    KeyMappingEnabled,
    KeyMappingDisabled,
    MidiRecordEnabled,
    MidiRecordDisabled,
    Updates,
    // Views
    Playlist,
    Pattern,
    PianoRoll,
    Mixer,
    // UI
    Browser,
    Settings,
    Add,
    AddPatternClip,
    AddPlaylistLane,
    Remove,
    BrowserCollapse,
    BrowserExpand,
    Quantize,
    ZoomIn,
    ZoomOut,
    Folder,
    OpenFolder,
    ScanPlugins,
    File,
    Audio,
    Midi,
    Plugin,
    ExternalPlugin,
}

impl IconName {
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
            IconName::Stop,
            IconName::Metronome,
            IconName::Volume,
            IconName::KeyboardShortcuts,
            IconName::KeyMappingEnabled,
            IconName::KeyMappingDisabled,
            IconName::MidiRecordEnabled,
            IconName::MidiRecordDisabled,
            IconName::Updates,
            IconName::Playlist,
            IconName::Pattern,
            IconName::PianoRoll,
            IconName::Mixer,
            IconName::Browser,
            IconName::Settings,
            IconName::Add,
            IconName::AddPatternClip,
            IconName::AddPlaylistLane,
            IconName::Remove,
            IconName::BrowserCollapse,
            IconName::BrowserExpand,
            IconName::Quantize,
            IconName::ZoomIn,
            IconName::ZoomOut,
            IconName::Folder,
            IconName::OpenFolder,
            IconName::ScanPlugins,
            IconName::File,
            IconName::Audio,
            IconName::Midi,
            IconName::Plugin,
            IconName::ExternalPlugin,
        ];

        for name in icon_names {
            let svg_bytes = load_svg_file(name);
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