//! hn-play: prototype viewer. Reads the player's own Hello Neighbor Alpha 1 `.pak` directly (nothing is
//! copied or shipped with this program), assembles the main level and lets you fly through it.
//!
//! Controls: click = capture mouse, Esc = release, WASD + mouse = fly, Q/E = down/up, Shift = fast,
//! 1..5 = toggle static / interactive / parts / items / cutscene groups, L = toggle bulb lights.

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;

use bevy::input::mouse::MouseMotion;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use bevy::render::render_asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::window::{CursorGrabMode, PrimaryWindow};
use hn_pak::scene::{Level, Xf};
use hn_pak::Pak;

const MAP: &str = "HelloNeighborReborn/Content/Maps/Gameplay.umap";
const CATEGORIES: [&str; 5] = ["static", "interactive", "parts", "items", "cutscene"];

#[derive(Resource)]
struct Game { level: Level, neighbor: Option<NeighborData> }

struct NeighborData {
    mesh: hn_pak::skmesh::SkeletalMesh,
    /// material slot -> decoded texture
    textures: HashMap<usize, hn_pak::texture::Texture>,
    xf: Xf,
}

#[derive(Component)] struct Cat(&'static str);
#[derive(Component)] struct BulbLight;
#[derive(Component)] struct FlyCam;
#[derive(Resource, Default)] struct Look { yaw: f32, pitch: f32 }

fn make_image(t: &hn_pak::texture::Texture) -> Image {
    let (levels, data) = t.mip_chain();
    let mut img = Image::new(Extent3d { width: t.width, height: t.height, depth_or_array_layers: 1 }, TextureDimension::D2, t.rgba.clone(), TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::RENDER_WORLD);
    img.texture_descriptor.mip_level_count = levels;
    img.data = data;
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat, address_mode_v: ImageAddressMode::Repeat, address_mode_w: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear, min_filter: ImageFilterMode::Linear, mipmap_filter: ImageFilterMode::Linear, ..default()
    });
    img
}

/// Unreal (left-handed, Z up, cm) -> Bevy (right-handed, Y up, m).
fn b(v: [f32; 3]) -> [f32; 3] { [v[0] * 0.01, v[2] * 0.01, v[1] * 0.01] }
fn bn(v: [f32; 3]) -> [f32; 3] { [v[0], v[2], v[1]] }

fn find_pak() -> Option<String> {
    if let Some(a) = std::env::args().nth(1) { return Some(a); }
    if let Ok(p) = std::env::var("HN_PAK") { return Some(p); }
    let tail = "steamapps\\common\\Hello Neighbor Alpha 1\\HelloNeighborReborn\\Content\\Paks\\HelloNeighborReborn-WindowsNoEditor.pak";
    let roots = ["C:\\Program Files (x86)\\Steam", "C:\\Program Files\\Steam", "D:\\SteamLibrary", "E:\\SteamLibrary", "F:\\SteamLibrary", "G:\\SteamLibrary", "H:\\SteamLibrary", "I:\\SteamLibrary", "J:\\SteamLibrary", "K:\\SteamLibrary", "D:\\Steam", "E:\\Steam"];
    roots.iter().map(|r| format!("{r}\\{tail}")).find(|p| std::path::Path::new(p).exists())
}

fn load() -> Result<Game, String> {
    let path = find_pak().ok_or("pak not found: pass its path as the first argument or set HN_PAK")?;
    println!("pak: {path}");
    let f = File::open(&path).map_err(|e| format!("{path}: {e}"))?;
    let mut pak = Pak::open(BufReader::new(f)).map_err(|e| e.to_string())?;
    println!("reading level (blueprints, meshes), this takes a while ...");
    let level = hn_pak::scene::load_level(&mut pak, MAP, 300_000)?;
    for n in &level.failed_meshes { println!("mesh not loaded: {n}"); }
    for n in &level.skipped_heavy { println!("mesh skipped (too heavy): {n}"); }
    for n in level.material_notes.iter().take(40) { println!("material: {n}"); }
    println!("materials with texture: {} of {} ({} decoded textures)", level.material_textures.values().filter(|t| t.is_some()).count(), level.material_textures.len(), level.textures.len());
    println!("placed components: {}, meshes: {}, skipped heavy: {}", level.placed.len(), level.meshes.len(), level.skipped_heavy.len());

    let find = |pak: &Pak<BufReader<File>>, file: &str| pak.entries.iter().find(|e| e.name.to_lowercase().ends_with(&file.to_lowercase())).map(|e| e.name.clone());
    let neighbor = (|| {
        let name = find(&pak, "/neighbour_lowpoly.uasset")?;
        let d = pak.read(&name).ok()?;
        let pkg = hn_pak::uasset::Package::parse(&d).ok()?;
        let i = pkg.exports.iter().position(|e| pkg.object(e.class_index).ends_with("SkeletalMesh"))?;
        let mesh = hn_pak::skmesh::parse(&d, &pkg, i).ok()?;
        let mut textures = HashMap::new();
        for slot in 0..mesh.materials.len() {
            let Some(png) = mesh.texture_name(slot) else { continue };
            let asset = format!("/{}.uasset", png.trim_end_matches(".png"));
            let Some(tn) = find(&pak, &asset) else { continue };
            let td = pak.read(&tn).ok()?;
            let tp = hn_pak::uasset::Package::parse(&td).ok()?;
            let ti = tp.exports.iter().position(|e| tp.object(e.class_index).ends_with("Texture2D"))?;
            if let Ok(t) = hn_pak::texture::parse(&td, &tp, ti) { textures.insert(slot, t); }
        }
        let loc = level.sosed.map(|x| x.loc).unwrap_or([0.0; 3]);
        let rot = level.sosed.map(|x| x.rot).unwrap_or([0.0; 3]);
        // assumption (unverified): the actor origin is the capsule centre, the mesh feet are 96 cm lower
        Some(NeighborData { mesh, textures, xf: Xf { loc: [loc[0], loc[1], loc[2] - 96.0], rot: [0.0, rot[1], 0.0], scale: [1.0; 3] } })
    })();
    println!("neighbor model: {}", if neighbor.is_some() { "loaded" } else { "not found" });
    Ok(Game { level, neighbor })
}

fn main() {
    let game = match load() {
        Ok(g) => g,
        Err(e) => { eprintln!("{e}"); std::process::exit(1) }
    };
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window { title: "HelloNeighbor-rs prototype".into(), ..default() }),
            ..default()
        }))
        .insert_resource(game)
        .insert_resource(Look::default())
        .insert_resource(ClearColor(Color::srgb(0.05, 0.06, 0.09)))
        .insert_resource(AmbientLight { color: Color::srgb(0.7, 0.75, 0.9), brightness: 250.0 })
        .add_systems(Startup, setup)
        .add_systems(Update, (cursor, fly, toggles))
        .run();
}

fn setup(mut commands: Commands, game: Res<Game>, mut meshes: ResMut<Assets<Mesh>>, mut materials: ResMut<Assets<StandardMaterial>>, mut images: ResMut<Assets<Image>>, mut look: ResMut<Look>) {
    // One merged mesh per group: positions are baked into world space.
    type Group = (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<[f32; 2]>, Vec<u32>);
    let mut data: HashMap<(&'static str, Option<String>, Option<String>), Group> = HashMap::new();
    let mut bulbs: HashMap<String, [f32; 3]> = HashMap::new();
    for pl in &game.level.placed {
        if pl.class.starts_with("BP_Bulb_") && !pl.class.starts_with("BP_BulbHolder") { bulbs.entry(pl.actor.clone()).or_insert_with(|| pl.location()); }
        let Some(Some(m)) = game.level.meshes.get(&pl.mesh) else { continue };
        let world: Vec<[f32; 3]> = m.positions.iter().map(|p| b(pl.world(*p))).collect();
        let norms: Vec<[f32; 3]> = m.normals.iter().map(|n| bn(pl.world_dir(*n))).collect();
        // The mapping is a reflection; pick the triangle winding that agrees with the normals.
        let mut vote = 0i32;
        for t in m.indices.chunks(3).step_by(1 + m.indices.len() / 3 / 64) {
            let (a, bb, c) = (world[t[0] as usize], world[t[1] as usize], world[t[2] as usize]);
            let u = Vec3::from(bb) - Vec3::from(a);
            let v = Vec3::from(c) - Vec3::from(a);
            let n = Vec3::from(norms[t[0] as usize]);
            vote += if u.cross(v).dot(n) >= 0.0 { 1 } else { -1 };
        }
        for sec in &m.sections {
            // texture of this material slot (None -> flat colour of the group)
            let mp = m.materials.get(sec.material.max(0) as usize).cloned();
            let tex = mp.as_ref().and_then(|mp| game.level.material_textures.get(mp)).cloned().flatten();
            // glass keeps its own group even when textured so it can be drawn translucent
            let glass = mp.as_ref().map_or(false, |x| { let l = x.to_lowercase(); l.contains("glass") });
            let mat_key = if tex.is_none() || glass { mp.clone() } else { None };
            let e = data.entry((pl.category(), tex, mat_key)).or_default();
            let mut remap: HashMap<u32, u32> = HashMap::new();
            for t in m.indices[sec.first_index as usize..(sec.first_index + sec.num_triangles * 3) as usize].chunks(3) {
                let ids: Vec<u32> = t.iter().map(|&vi| *remap.entry(vi).or_insert_with(|| {
                    e.0.push(world[vi as usize]); e.1.push(norms[vi as usize]); e.2.push(m.uvs.get(vi as usize).copied().unwrap_or([0.0, 0.0]));
                    (e.0.len() - 1) as u32
                })).collect();
                if vote >= 0 { e.3.extend([ids[0], ids[1], ids[2]]); } else { e.3.extend([ids[0], ids[2], ids[1]]); }
            }
        }
    }
    let colors = [("static", Color::srgb(0.78, 0.78, 0.74)), ("interactive", Color::srgb(0.45, 0.62, 0.9)), ("parts", Color::srgb(0.95, 0.8, 0.3)), ("items", Color::srgb(0.95, 0.5, 0.2)), ("cutscene", Color::srgb(0.7, 0.4, 0.85))];
    let mut handles: HashMap<String, Handle<Image>> = HashMap::new();
    let mut keys: Vec<(&'static str, Option<String>, Option<String>)> = data.keys().cloned().collect();
    keys.sort();
    println!("material groups: {}", keys.len());
    for key in keys {
        let (cat, tex, mat_name) = key.clone();
        let Some((pos, nor, uv, idx)) = data.remove(&key) else { continue };
        if cat == "cutscene" {
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for p in &pos { for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
            println!("cutscene group (hidden, key 5): {} vertices, x {:.0}..{:.0} y {:.0}..{:.0} z {:.0}..{:.0} (metres, Bevy axes)", pos.len(), lo[0], hi[0], lo[1], hi[1], lo[2], hi[2]);
        }
        let color = colors.iter().find(|c| c.0 == cat).map(|c| c.1).unwrap_or(Color::WHITE);
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, nor);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
        mesh.insert_indices(Indices::U32(idx));
        let mut mat = StandardMaterial { base_color: color, perceptual_roughness: 0.9, double_sided: true, cull_mode: None, ..default() };
        if let Some(mp) = &mat_name {
            // no texture: use the material's own colour, or a neutral grey; glass is see-through
            let lower = mp.to_lowercase();
            if let Some(c) = game.level.material_colors.get(mp) { mat.base_color = Color::linear_rgb(c[0], c[1], c[2]); } else { mat.base_color = Color::srgb(0.6, 0.6, 0.6); }
            if lower.contains("glass") || lower.contains("window") { mat.base_color = Color::srgba(0.75, 0.88, 1.0, 0.25); mat.alpha_mode = AlphaMode::Blend; mat.perceptual_roughness = 0.1; }
        }
        if let Some(tp) = &tex {
            if let Some(t) = game.level.textures.get(tp) {
                let h = handles.entry(tp.clone()).or_insert_with(|| images.add(make_image(t))).clone();
                mat.base_color = Color::WHITE;
                mat.base_color_texture = Some(h);
                // foliage / fences / grates: cut out clearly transparent pixels
                if t.transparent_share() > 0.02 { mat.alpha_mode = AlphaMode::Mask(0.5); }
            }
        }
        commands.spawn((
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(materials.add(mat)),
            if cat == "cutscene" { Visibility::Hidden } else { Visibility::Inherited },
            Cat(CATEGORIES.iter().find(|c| **c == cat).unwrap()),
        ));
    }

    // Terrain (heightmap of the landscape); colour is a placeholder, layers/weights are not read yet.
    match &game.level.terrain {
        Ok(t) => {
            for n in &t.notes { println!("terrain: {n}"); }
            let pos: Vec<[f32; 3]> = t.positions.iter().map(|p| b(*p)).collect();
            // keep triangles facing up in Bevy space (Y up)
            let mut idx = t.indices.clone();
            let up: f32 = idx.chunks(3).take(2000).map(|c| { let (a, bb, cc) = (Vec3::from(pos[c[0] as usize]), Vec3::from(pos[c[1] as usize]), Vec3::from(pos[c[2] as usize])); (bb - a).cross(cc - a).y.signum() }).sum();
            if up < 0.0 { for c in idx.chunks_mut(3) { c.swap(1, 2); } }
            let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos.clone());
            // The terrain material blends several layers by weight maps (not read yet): use one grass texture and
            // tile it about every 6 m (assumption: the landscape UVs span the whole terrain).
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for p in &pos { lo[0] = lo[0].min(p[0]); lo[1] = lo[1].min(p[2]); hi[0] = hi[0].max(p[0]); hi[1] = hi[1].max(p[2]); }
            let (ulo, uhi) = t.uvs.iter().fold((f32::MAX, f32::MIN), |a, u| (a.0.min(u[0]), a.1.max(u[0])));
            let tiles = ((hi[0] - lo[0]) / 6.0).max(1.0) / (uhi - ulo).max(1e-3);
            let uv: Vec<[f32; 2]> = t.uvs.iter().map(|u| [u[0] * tiles, u[1] * tiles]).collect();
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
            mesh.insert_indices(Indices::U32(idx));
            mesh.compute_smooth_normals();
            let ground = game.level.ground_textures.iter().find(|(p, _)| { let l = p.to_lowercase(); l.contains("grass") && !l.contains("norm") }).or(game.level.ground_textures.first());
            for (p, _) in &game.level.ground_textures { println!("ground texture: {p}"); }
            let mut gm = StandardMaterial { base_color: Color::srgb(0.32, 0.45, 0.22), perceptual_roughness: 1.0, double_sided: true, cull_mode: None, ..default() };
            if let Some((_, tx)) = ground { gm.base_color = Color::WHITE; gm.base_color_texture = Some(images.add(make_image(tx))); }
            commands.spawn((Mesh3d(meshes.add(mesh)), MeshMaterial3d(materials.add(gm))));
        }
        Err(e) => println!("terrain: not loaded ({e})"),
    }

    // Lights. Bulb positions are real (from the map); brightness and the sun are guesses for now.
    for (_, p) in bulbs {
        let q = b(p);
        commands.spawn((PointLight { intensity: 60_000.0, range: 7.0, shadows_enabled: false, color: Color::srgb(1.0, 0.92, 0.75), ..default() }, Transform::from_xyz(q[0], q[1], q[2]), BulbLight));
    }
    commands.spawn((DirectionalLight { illuminance: 6000.0, shadows_enabled: false, color: Color::srgb(1.0, 0.95, 0.85), ..default() }, Transform::from_xyz(0.0, 10.0, 0.0).looking_to(Vec3::new(-0.4, -1.0, -0.3), Vec3::Y)));

    // Neighbour in bind (T) pose, textured.
    if let Some(n) = &game.neighbor {
        for (si, sec) in n.mesh.sections.iter().enumerate() {
            let _ = si;
            let mut pos = Vec::new(); let mut uv = Vec::new(); let mut idx: Vec<u32> = Vec::new();
            let mut map: HashMap<u16, u32> = HashMap::new();
            for t in 0..sec.num_triangles as usize {
                let bi = sec.base_index as usize + t * 3;
                let tri: Vec<u32> = (0..3).map(|k| {
                    let vi = n.mesh.indices[bi + k];
                    *map.entry(vi).or_insert_with(|| { let v = &n.mesh.vertices[vi as usize]; pos.push(b(n.xf.apply(v.pos))); uv.push(v.uv); (pos.len() - 1) as u32 })
                }).collect();
                idx.extend([tri[0], tri[2], tri[1]]);
            }
            let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
            mesh.insert_indices(Indices::U32(idx));
            mesh.compute_smooth_normals();
            let slot = sec.material as usize;
            let tex = n.textures.get(&slot).map(|t| images.add(Image::new(Extent3d { width: t.width, height: t.height, depth_or_array_layers: 1 }, TextureDimension::D2, t.rgba.clone(), TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::RENDER_WORLD)));
            let hair = n.mesh.texture_name(slot).map_or(false, |s| s.starts_with("hair"));
            commands.spawn((Mesh3d(meshes.add(mesh)), MeshMaterial3d(materials.add(StandardMaterial {
                base_color_texture: tex, perceptual_roughness: 0.8, double_sided: true, cull_mode: None,
                alpha_mode: if hair { AlphaMode::Mask(0.5) } else { AlphaMode::Opaque }, ..default() }))));
        }
    }

    // Camera at the player start (assumption: eye ~ 1.6 m above the floor, floor ~ 90 cm under the capsule centre).
    let start = game.level.player_start.map(|x| x.loc).unwrap_or([0.0, 0.0, 200.0]);
    let p = b([start[0], start[1], start[2] + 70.0]);
    look.yaw = 0.0;
    commands.spawn((Camera3d::default(), Tonemapping::None, Projection::Perspective(PerspectiveProjection { fov: 1.2, near: 0.05, ..default() }), Transform::from_xyz(p[0], p[1], p[2]), FlyCam));
}

fn cursor(mut windows: Query<&mut Window, With<PrimaryWindow>>, mouse: Res<ButtonInput<MouseButton>>, keys: Res<ButtonInput<KeyCode>>) {
    let Ok(mut w) = windows.get_single_mut() else { return };
    if mouse.just_pressed(MouseButton::Left) { w.cursor_options.grab_mode = CursorGrabMode::Locked; w.cursor_options.visible = false; }
    if keys.just_pressed(KeyCode::Escape) { w.cursor_options.grab_mode = CursorGrabMode::None; w.cursor_options.visible = true; }
}

fn fly(time: Res<Time>, keys: Res<ButtonInput<KeyCode>>, mut motion: EventReader<MouseMotion>, mut look: ResMut<Look>, windows: Query<&Window, With<PrimaryWindow>>, mut cam: Query<&mut Transform, With<FlyCam>>) {
    let Ok(mut t) = cam.get_single_mut() else { return };
    let locked = windows.get_single().map_or(false, |w| w.cursor_options.grab_mode == CursorGrabMode::Locked);
    for m in motion.read() {
        if locked { look.yaw -= m.delta.x * 0.002; look.pitch = (look.pitch - m.delta.y * 0.002).clamp(-1.5, 1.5); }
    }
    t.rotation = Quat::from_euler(EulerRot::YXZ, look.yaw, look.pitch, 0.0);
    let mut d = Vec3::ZERO;
    if keys.pressed(KeyCode::KeyW) { d += *t.forward(); }
    if keys.pressed(KeyCode::KeyS) { d -= *t.forward(); }
    if keys.pressed(KeyCode::KeyD) { d += *t.right(); }
    if keys.pressed(KeyCode::KeyA) { d -= *t.right(); }
    if keys.pressed(KeyCode::KeyE) { d += Vec3::Y; }
    if keys.pressed(KeyCode::KeyQ) { d -= Vec3::Y; }
    let speed = if keys.pressed(KeyCode::ShiftLeft) { 12.0 } else { 3.5 };
    t.translation += d.normalize_or_zero() * speed * time.delta_secs();
}

fn toggles(keys: Res<ButtonInput<KeyCode>>, mut cats: Query<(&Cat, &mut Visibility)>, mut lights: Query<&mut Visibility, (With<BulbLight>, Without<Cat>)>) {
    let map = [(KeyCode::Digit1, "static"), (KeyCode::Digit2, "interactive"), (KeyCode::Digit3, "parts"), (KeyCode::Digit4, "items"), (KeyCode::Digit5, "cutscene")];
    for (k, name) in map {
        if keys.just_pressed(k) {
            for (c, mut v) in &mut cats { if c.0 == name { *v = if *v == Visibility::Hidden { Visibility::Inherited } else { Visibility::Hidden }; } }
        }
    }
    if keys.just_pressed(KeyCode::KeyL) {
        for mut v in &mut lights { *v = if *v == Visibility::Hidden { Visibility::Inherited } else { Visibility::Hidden }; }
    }
}
