//! Load a version 1 Atelier atlas through Bevy and play a sprite by name.
use bevy::{
    asset::{AssetLoader, LoadContext, io::Reader},
    image::{CompressedImageFormats, ImageSampler, ImageType},
    prelude::*,
    sprite::Anchor,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    time::Duration,
};

pub struct AtelierPlugin;

impl Plugin for AtelierPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<AtelierAtlas>()
            .register_asset_loader(Loader)
            .add_systems(Update, animate);
    }
}

#[derive(Deserialize)]
struct Index {
    version: u32,
    pages: Vec<Page>,
    sprites: BTreeMap<String, Strip>,
}

#[derive(Deserialize)]
struct Page {
    file: String,
    width: u32,
    height: u32,
}

#[derive(Deserialize)]
struct Strip {
    source_size: [u32; 2],
    frames: Vec<Frame>,
    tags: Vec<Tag>,
}

#[derive(Deserialize)]
struct Frame {
    page: usize,
    rect: [u32; 4],
    offset: [u32; 2],
    duration_ms: u32,
}

#[derive(Deserialize)]
struct Tag {
    name: String,
    from: usize,
    to: usize,
    direction: Direction,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Direction {
    Forward,
    Reverse,
    Pingpong,
}

impl Index {
    fn parse(data: &[u8]) -> Result<Self, String> {
        let index: Self =
            serde_json::from_slice(data).map_err(|e| format!("invalid Atelier index: {e}"))?;
        if index.version != 1 {
            return Err(format!("unsupported atlas version {}", index.version));
        }
        if index.pages.is_empty() || index.sprites.is_empty() {
            return Err("empty atlas".into());
        }
        let mut pixels = 0u64;
        for page in &index.pages {
            if page.file.contains(['/', '\\', ':', '#'])
                || !page.file.ends_with(".png")
                || !(1..=8192).contains(&page.width)
                || !(1..=8192).contains(&page.height)
            {
                return Err(format!("invalid PNG page '{}'", page.file));
            }
            pixels += u64::from(page.width) * u64::from(page.height);
            if pixels > 64 * 1024 * 1024 {
                return Err("atlas exceeds 64 megapixels".into());
            }
        }
        for (name, strip) in &index.sprites {
            let [width, height] = strip.source_size;
            if name.is_empty() || strip.frames.is_empty() || width > 4096 || height > 4096 {
                return Err(format!("invalid sprite '{name}'"));
            }
            for (i, frame) in strip.frames.iter().enumerate() {
                let page = index
                    .pages
                    .get(frame.page)
                    .ok_or_else(|| format!("{name} frame {i}: missing page {}", frame.page))?;
                let [x, y, w, h] = frame.rect;
                let [dx, dy] = frame.offset;
                let fits = |pos: u32, size: u32, limit: u32| {
                    pos.checked_add(size).is_some_and(|end| end <= limit)
                };
                if w == 0
                    || h == 0
                    || frame.duration_ms == 0
                    || !fits(x, w, page.width)
                    || !fits(y, h, page.height)
                    || !fits(dx, w, width)
                    || !fits(dy, h, height)
                {
                    return Err(format!("{name} frame {i}: invalid bounds or duration"));
                }
            }
            let mut names = BTreeSet::new();
            for tag in &strip.tags {
                if tag.name.is_empty()
                    || !names.insert(&tag.name)
                    || tag.from > tag.to
                    || tag.to >= strip.frames.len()
                {
                    return Err(format!("{name}: invalid tag '{}'", tag.name));
                }
            }
        }
        Ok(index)
    }
}

#[derive(Asset, TypePath)]
pub struct AtelierAtlas {
    index: Index,
    #[dependency]
    pages: Vec<Handle<Image>>,
}

#[derive(TypePath)]
struct Loader;

impl AssetLoader for Loader {
    type Asset = AtelierAtlas;
    type Settings = ();
    type Error = io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        context: &mut LoadContext<'_>,
    ) -> io::Result<AtelierAtlas> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let invalid = |msg: String| io::Error::new(io::ErrorKind::InvalidData, msg);
        let index = Index::parse(&bytes).map_err(invalid)?;
        let mut images = Vec::new();
        for page in &index.pages {
            let path = context
                .path()
                .resolve_embed_str(&page.file)
                .map_err(|e| invalid(e.to_string()))?;
            let data = context
                .read_asset_bytes(path)
                .await
                .map_err(|e| invalid(format!("{}: {e}", page.file)))?;
            let image = Image::from_buffer(
                &data,
                ImageType::Extension("png"),
                CompressedImageFormats::NONE,
                true,
                ImageSampler::nearest(),
                Default::default(),
            )
            .map_err(|e| invalid(format!("{}: {e}", page.file)))?;
            if (image.width(), image.height()) != (page.width, page.height) {
                return Err(invalid(format!(
                    "{}: page dimensions disagree with index",
                    page.file
                )));
            }
            images.push(image);
        }
        // Publish labeled images only after every page decoded successfully.
        let pages = images
            .into_iter()
            .enumerate()
            .map(|(i, image)| context.add_labeled_asset(format!("page-{i}"), image))
            .collect();
        Ok(AtelierAtlas { index, pages })
    }

    // Typed loads work for ordinary .json indexes without claiming all JSON files.
    fn extensions(&self) -> &[&str] {
        &["atelier.json"]
    }
}

/// A composited sprite rectangle with an anchor relative to the original canvas.
#[derive(Clone, Debug)]
pub struct Pose {
    pub frame: usize,
    pub image: Handle<Image>,
    pub rect: Rect,
    pub anchor: Anchor,
    pub duration: Duration,
}

impl AtelierAtlas {
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.index.sprites.keys().map(String::as_str)
    }

    /// Use None for the whole timeline, including for a sprite without tags.
    pub fn play(&self, name: &str, tag: Option<&str>) -> Result<Playback, String> {
        let strip = self
            .index
            .sprites
            .get(name)
            .ok_or_else(|| format!("unknown sprite '{name}'"))?;
        let order: Vec<usize> = if let Some(label) = tag {
            let tag = strip
                .tags
                .iter()
                .find(|t| t.name == label)
                .ok_or_else(|| format!("{name}: unknown tag '{label}'"))?;
            let mut order: Vec<_> = (tag.from..=tag.to).collect();
            match tag.direction {
                Direction::Reverse => order.reverse(),
                Direction::Pingpong => order.extend((tag.from + 1..tag.to).rev()),
                Direction::Forward => {}
            }
            order
        } else {
            (0..strip.frames.len()).collect()
        };
        let center = UVec2::from_array(strip.source_size).as_vec2() * 0.5;
        let mut total = 0;
        let poses = order
            .into_iter()
            .map(|i| {
                let frame = &strip.frames[i];
                let [x, y, w, h] = frame.rect;
                let min = UVec2::new(x, y).as_vec2();
                let size = UVec2::new(w, h).as_vec2();
                let offset = UVec2::from_array(frame.offset).as_vec2();
                // Bevy anchors use the centre of the cropped quad and a positive Y up.
                let anchor =
                    Anchor(((center - offset) / size - Vec2::splat(0.5)) * Vec2::new(1., -1.));
                let duration = Duration::from_millis(u64::from(frame.duration_ms));
                total += duration.as_nanos();
                Pose {
                    frame: i,
                    image: self.pages[frame.page].clone(),
                    rect: Rect::from_corners(min, min + size),
                    anchor,
                    duration,
                }
            })
            .collect();
        Ok(Playback {
            poses,
            total,
            index: 0,
            elapsed: 0,
        })
    }
}

/// Spawn this component alongside a Transform. The plugin supplies the Sprite.
#[derive(Component, Clone, Debug)]
#[require(Sprite)]
pub struct Playback {
    poses: Vec<Pose>,
    total: u128,
    index: usize,
    elapsed: u128,
}

impl Playback {
    pub fn current(&self) -> &Pose {
        &self.poses[self.index]
    }

    /// Preserve sub-millisecond remainder. Skip whole cycles in constant time.
    pub fn advance(&mut self, delta: Duration) -> &Pose {
        self.elapsed += delta.as_nanos() % self.total;
        while self.elapsed >= self.current().duration.as_nanos() {
            self.elapsed -= self.current().duration.as_nanos();
            self.index = (self.index + 1) % self.poses.len();
        }
        self.current()
    }
}

fn animate(time: Res<Time>, mut query: Query<(&mut Playback, &mut Sprite, &mut Anchor)>) {
    for (mut playback, mut sprite, mut anchor) in &mut query {
        let pose = playback.advance(time.delta());
        if sprite.image != pose.image || sprite.rect != Some(pose.rect) {
            sprite.image = pose.image.clone();
            sprite.rect = Some(pose.rect);
        }
        *anchor = pose.anchor;
    }
}

#[cfg(test)]
mod tests;
