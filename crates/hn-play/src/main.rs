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
    let level = hn_pak::scene::load_level(&mut pak, MAP, 40_000)?;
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
    let mut data: HashMap<&'static str, (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<[f32; 2]>, Vec<u32>)> = HashMap::new();
    let mut bulbs: HashMap<String, [f32; 3]> = HashMap::new();
    for pl in &game.level.placed {
        if pl.class.starts_with("BP_Bulb_") && !pl.class.starts_with("BP_BulbHolder") { bulbs.entry(pl.actor.clone()).or_insert_with(|| pl.location()); }
        let Some(Some(m)) = game.level.meshes.get(&pl.mesh) else { continue };
        let e = data.entry(pl.category()).or_default();
        let base = e.0.len() as u32;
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
        e.0.extend(world);
        e.1.extend(norms);
        e.2.extend(m.uvs.iter().copied());
        for t in m.indices.chunks(3) {
            if vote >= 0 { e.3.extend([base + t[0], base + t[1], base + t[2]]); } else { e.3.extend([base + t[0], base + t[2], base + t[1]]); }
        }
    }
    let colors = [("static", Color::srgb(0.78, 0.78, 0.74)), ("interactive", Color::srgb(0.45, 0.62, 0.9)), ("parts", Color::srgb(0.95, 0.8, 0.3)), ("items", Color::srgb(0.95, 0.5, 0.2)), ("cutscene", Color::srgb(0.7, 0.4, 0.85))];
    for (cat, color) in colors {
        let Some((pos, nor, uv, idx)) = data.remove(cat) else { continue };
        println!("group {cat}: {} vertices", pos.len());
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, nor);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
        mesh.insert_indices(Indices::U32(idx));
        commands.spawn((
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(materials.add(StandardMaterial { base_color: color, perceptual_roughness: 0.9, double_sided: true, cull_mode: None, ..default() })),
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
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, t.uvs.clone());
            mesh.insert_indices(Indices::U32(idx));
            mesh.compute_smooth_normals();
            commands.spawn((Mesh3d(meshes.add(mesh)), MeshMaterial3d(materials.add(StandardMaterial { base_color: Color::srgb(0.32, 0.45, 0.22), perceptual_roughness: 1.0, double_sided: true, cull_mode: None, ..default() }))));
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
