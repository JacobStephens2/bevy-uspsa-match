//! Practical Range in Bevy: a 3D first-person practical-shooting (USPSA) range. Make ready,
//! wait for the buzzer, then move around and shoot: paper targets with A/C/D
//! zones and steel poppers score, no-shoots penalize. Scored on hit factor.
//!
//! Desktop and browser: WASD to move, mouse to look, left-click to fire.
//! Touch: left thumb to move, drag the right side to look, FIRE to shoot.
//!
//! Targets and the range are built from primitive meshes (no art assets) and
//! every sound is synthesized at startup (no audio files).

mod audio;
mod game;

use audio::{AudioAssets, Sfx, build_audio_assets, play_sfx};
use bevy::audio::{AudioSource, Volume};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::prelude::*;
use bevy::sprite::Anchor;
use bevy::window::{CursorGrabMode, CursorOptions};
use game::{MAG_SIZE, Match, Phase, RELOAD_TIME, TKind};
use rand::Rng;
use std::f32::consts::{PI, TAU};

const EYE_H: f32 = 1.6;
const MOVE_SPEED: f32 = 4.2;
const BOUND_X: f32 = 8.0;
const BOUND_Z_NEAR: f32 = 12.0;
const BOUND_Z_FAR: f32 = -1.0;

// HUD button geometry (in the 2D overlay's world space).
// Sized for thumbs: a phone held sideways shows this layout at under half size.
const BTN_W: f32 = 270.0;
const BTN_H: f32 = 92.0;
const MATCH_BTN_Y: f32 = 262.0;
const MATCH_BTN_XS: [f32; 3] = [-160.0, 0.0, 160.0];
const FIRE_R: f32 = 95.0;
const FIRE_Y: f32 = -250.0;
const JOY_R: f32 = 120.0;
const HEALTH_W: f32 = 320.0;
const HEALTH_Y: f32 = 350.0;

// ---------------------------------------------------------------------------
// Markers / resources
// ---------------------------------------------------------------------------

#[derive(Component)]
struct Player {
    yaw: f32,
    pitch: f32,
}
#[derive(Component)]
struct HudCam;
#[derive(Component)]
struct TargetEntity;
#[derive(Component)]
struct SteelPlate(usize);

/// A readout and its text size, which grows on a phone.
#[derive(Component)]
struct HudText(f32);

/// A printed zone of a paper target, which turns green once the target has its two hits.
#[derive(Component)]
struct PaperZone {
    target: usize,
    plain: Handle<StandardMaterial>,
    done: Handle<StandardMaterial>,
}

/// The check mark on a finished paper target.
#[derive(Component)]
struct DoneMark(usize);
#[derive(Component)]
struct Hole;
#[derive(Component)]
struct EnemyRoot(usize);
#[derive(Component)]
struct EnemyTorso(usize);
#[derive(Component)]
struct EnemyFlash(usize);
#[derive(Component)]
struct HealthBack;
#[derive(Component)]
struct HealthFill;
#[derive(Component)]
struct DamageFlash;

/// Keeps a HUD item this far in from the left (-1) or right (1) edge of the screen.
#[derive(Component)]
struct FromEdge {
    side: f32,
    inset: f32,
}
/// Shown only while the player is using a touch screen.
#[derive(Component)]
struct TouchOnly;
#[derive(Component)]
struct Prompt;
#[derive(Component)]
struct Hint;
#[derive(Component)]
struct Pistol {
    shots: u32,
    kick: f32, // 1 at the shot, back to 0
}
#[derive(Component)]
struct PistolSlide;
#[derive(Component)]
struct PistolFlash;

const PISTOL_REST: Vec3 = Vec3::new(0.16, -0.17, -0.48);
/// Where the pistol sits while aiming: the tops of its sights level with the eye.
const PISTOL_AIMED: Vec3 = Vec3::new(0.0, -0.060, -0.42);
const FIELD_OF_VIEW: f32 = 60.0; // degrees, top to bottom
const HIP_SPREAD: f32 = 0.007; // radians a shot can stray without the sights; none with them
const AIM_ZOOM: f32 = 1.35;
const AIM_TIME: f32 = 0.14; // seconds to bring the sights up
const TAP_TIME: f32 = 0.25; // a shorter right click switches aiming on or off
const JACKET: Color = Color::srgb(0.17, 0.19, 0.22);

#[derive(Clone, Copy, PartialEq, Eq)]
enum HudKind {
    Time,
    Shots,
    Remain,
    Status,
    Ammo,
}
#[derive(Component)]
struct HudLabel(HudKind);
#[derive(Component)]
struct ResultText;
#[derive(Component)]
struct ResultPanel;
#[derive(Component)]
struct JoyBase;
#[derive(Component)]
struct JoyKnob;

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Btn {
    Ready,
    Stop,
    Next,
    Fire,
    Reload,
}
#[derive(Component)]
struct BtnLabel(Btn);

/// Per-frame control intent, filled by the input systems.
#[derive(Resource, Default)]
struct Controls {
    move_vec: Vec2, // x = strafe, y = forward
    look: Vec2,     // yaw delta, pitch delta
    fire: bool,
}

/// How the player is playing right now.
#[derive(Resource, Default)]
struct Hands {
    /// They last used a touch screen rather than a mouse.
    touch: bool,
    /// The mouse is aiming, so its pointer is hidden and held in the window.
    aiming: bool,
    /// Seconds since we asked for the mouse; a browser takes a moment to give it.
    asked: f32,
}

/// Aiming down the pistol's sights. Hold the right button, or click it to switch
/// aiming on and off (a trackpad can't hold the right button and click the left one).
#[derive(Resource, Default)]
struct Sights {
    up: bool,
    was_up: bool,
    held: f32,
    amount: f32, // 0 at the hip .. 1 at the eye
}

impl Sights {
    fn eased(&self) -> f32 {
        self.amount * self.amount * (3.0 - 2.0 * self.amount)
    }
    /// How much closer things look right now.
    fn zoom(&self) -> f32 {
        1.0 + (AIM_ZOOM - 1.0) * self.eased()
    }
}

#[derive(Component)]
struct Crosshair;

/// Tracks which touches drive the move stick and the look drag.
#[derive(Resource, Default)]
struct TouchPad {
    move_id: Option<u64>,
    move_origin: Vec2,
    move_world: Vec2,
    look_id: Option<u64>,
    look_last: Vec2,
}

const FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/DejaVuSans.ttf");

// ---------------------------------------------------------------------------
// App
// ---------------------------------------------------------------------------

#[bevy_main]
pub fn main() {
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Practical Range".to_string(),
                resolution: (1100u32, 820u32).into(),
                resizable: true,
                // Browser: draw into the page's canvas (see web/index.html).
                canvas: Some("#range".to_string()),
                fit_canvas_to_parent: true,
                ..default()
            }),
            ..default()
        }))
        .insert_resource(GlobalVolume::new(Volume::Linear(0.6))) // room for sounds to overlap
        .insert_resource(ClearColor(Color::srgb(0.53, 0.62, 0.75))) // sky
        .insert_resource(Match::new())
        .init_resource::<Controls>()
        .init_resource::<TouchPad>()
        .init_resource::<Sights>()
        .insert_resource(Hands { touch: starts_with_touch(), ..default() })
        .add_systems(Startup, setup)
        .add_systems(
            Update,
            (
                place_hud,
                hold_mouse,
                raise_sights,
                gather_input,
                apply_look_move,
                fire_system,
                animate_pistol,
                clock,
                spawn_targets,
                sync_steel,
                sync_paper,
                sync_enemies,
                hud,
                prompts,
                health_hud,
                play_pending_sounds,
            )
                .chain(),
        )
        .run();
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut sources: ResMut<Assets<AudioSource>>,
    mut fonts: ResMut<Assets<Font>>,
) {
    // First-person camera = the player's eye.
    commands.spawn((
        Camera3d::default(),
        Camera {
            order: 0,
            ..default()
        },
        Tonemapping::None,
        Projection::Perspective(PerspectiveProjection {
            fov: FIELD_OF_VIEW.to_radians(),
            ..default()
        }),
        AmbientLight {
            color: Color::WHITE,
            brightness: 320.0,
            ..default()
        },
        Transform::from_xyz(0.0, EYE_H, 7.0),
        Visibility::default(),
        Player { yaw: 0.0, pitch: 0.0 },
    ))
    .with_children(|camera| spawn_pistol(camera, &mut meshes, &mut materials));
    // 2D HUD camera drawn on top.
    commands.spawn((
        Camera2d,
        Camera {
            order: 1,
            clear_color: ClearColorConfig::None,
            ..default()
        },
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: bevy::camera::ScalingMode::AutoMin {
                min_width: 1120.0,
                min_height: 840.0,
            },
            ..OrthographicProjection::default_2d()
        }),
        HudCam,
    ));

    // Sun.
    commands.spawn((
        DirectionalLight {
            illuminance: 5200.0,
            shadows_enabled: true,
            ..default()
        },
        Transform::from_xyz(5.0, 10.0, 5.0).looking_at(Vec3::new(0.0, 1.0, -6.0), Vec3::Y),
    ));

    // Ground + back berm + side walls.
    let ground_mat = materials.add(Color::srgb(0.33, 0.40, 0.25));
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(40.0, 0.2, 44.0))),
        MeshMaterial3d(ground_mat.clone()),
        Transform::from_xyz(0.0, -0.1, -8.0),
    ));
    let berm_mat = materials.add(Color::srgb(0.42, 0.36, 0.27));
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(40.0, 6.0, 1.0))),
        MeshMaterial3d(berm_mat.clone()),
        Transform::from_xyz(0.0, 2.5, -13.5),
    ));
    for sx in [-16.0f32, 16.0] {
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(1.0, 6.0, 40.0))),
            MeshMaterial3d(berm_mat.clone()),
            Transform::from_xyz(sx, 2.5, -6.0),
        ));
    }

    // Fault lines: orange boards on the ground where the player has to stop.
    let line_mat = materials.add(Color::srgb(0.93, 0.45, 0.12));
    let (left, right) = (-BOUND_X - 0.45, BOUND_X + 0.45);
    let (front, back) = (BOUND_Z_FAR - 0.45, BOUND_Z_NEAR + 0.45);
    for (x, z, w, d) in [
        (0.0, front, right - left, 0.12),
        (0.0, back, right - left, 0.12),
        (left, (front + back) / 2.0, 0.12, back - front),
        (right, (front + back) / 2.0, 0.12, back - front),
    ] {
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(w, 0.08, d))),
            MeshMaterial3d(line_mat.clone()),
            Transform::from_xyz(x, 0.04, z),
            NotShadowCaster,
            NotShadowReceiver,
        ));
    }

    // Font + audio.
    let font = fonts.add(Font::try_from_bytes(FONT_BYTES.to_vec()).expect("valid font"));
    let assets = build_audio_assets(&mut sources);
    commands.spawn((
        AudioPlayer::new(assets.music.clone()),
        PlaybackSettings::LOOP.with_volume(Volume::Linear(0.26)),
    ));
    commands.insert_resource(assets);

    build_hud(&mut commands, &font);
}

/// The pistol the player sees, in the lower right of the view. Forward is -Z.
fn spawn_pistol(
    camera: &mut ChildSpawnerCommands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    let mut paint = |r, g, b| materials.add(Color::srgb(r, g, b));
    let steel = paint(0.24, 0.25, 0.28);
    let frame = paint(0.10, 0.10, 0.11);
    let sight = paint(0.95, 0.45, 0.15);
    let skin = paint(0.74, 0.56, 0.43);
    let sleeve = paint(0.23, 0.30, 0.24);
    let flash = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.88, 0.45),
        unlit: true,
        ..default()
    });
    let mut part = |parent: &mut ChildSpawnerCommands, mat: &Handle<StandardMaterial>, pos: [f32; 3], size: [f32; 3], pitch: f32, yaw: f32| {
        parent.spawn((
            Mesh3d(meshes.add(Cuboid::from_size(size.into()))),
            MeshMaterial3d(mat.clone()),
            Transform::from_translation(pos.into())
                .with_rotation(Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0)),
            NotShadowCaster,
        ));
    };

    camera
        .spawn((
            Transform::from_translation(PISTOL_REST),
            Visibility::default(),
            Pistol { shots: 0, kick: 0.0 },
        ))
        .with_children(|p| {
            // The slide moves on its own when the pistol fires.
            p.spawn((Transform::default(), Visibility::default(), PistolSlide))
                .with_children(|p| {
                    part(p, &steel, [0.0, 0.030, -0.02], [0.036, 0.036, 0.24], 0.0, 0.0);
                    part(p, &sight, [0.0, 0.054, -0.13], [0.006, 0.012, 0.010], 0.0, 0.0);
                    part(p, &frame, [-0.011, 0.054, 0.09], [0.008, 0.012, 0.010], 0.0, 0.0);
                    part(p, &frame, [0.011, 0.054, 0.09], [0.008, 0.012, 0.010], 0.0, 0.0);
                    for i in 0..4 {
                        part(p, &frame, [0.0, 0.030, 0.085 - i as f32 * 0.012], [0.038, 0.028, 0.004], 0.0, 0.0);
                    }
                });
            // Frame, grip, trigger guard and trigger.
            part(p, &frame, [0.0, 0.004, -0.02], [0.032, 0.020, 0.22], 0.0, 0.0);
            part(p, &frame, [0.0, -0.055, 0.065], [0.034, 0.125, 0.052], -0.24, 0.0);
            part(p, &frame, [0.0, -0.036, -0.010], [0.010, 0.006, 0.065], 0.0, 0.0);
            part(p, &frame, [0.0, -0.020, -0.042], [0.010, 0.036, 0.006], 0.0, 0.0);
            part(p, &steel, [0.0, -0.018, -0.004], [0.006, 0.024, 0.006], 0.2, 0.0);
            // Hands and sleeves.
            part(p, &skin, [0.012, -0.060, 0.070], [0.058, 0.085, 0.070], -0.24, 0.0);
            part(p, &skin, [-0.026, -0.066, 0.050], [0.036, 0.075, 0.080], -0.24, 0.0);
            part(p, &sleeve, [0.045, -0.125, 0.205], [0.075, 0.080, 0.240], 0.38, 0.21);
            part(p, &sleeve, [-0.085, -0.130, 0.185], [0.075, 0.080, 0.260], 0.38, -0.42);
        })
        .with_child((
            Mesh3d(meshes.add(Sphere::new(0.5))),
            MeshMaterial3d(flash),
            Transform::from_xyz(0.0, 0.030, -0.20).with_scale(Vec3::new(0.05, 0.05, 0.11)),
            Visibility::Hidden,
            NotShadowCaster,
            PistolFlash,
        ));
}

/// Kick for each shot, and a dip out of view and back while reloading.
#[allow(clippy::type_complexity)]
fn animate_pistol(
    time: Res<Time>,
    m: Res<Match>,
    sights: Res<Sights>,
    mut pistol: Query<(&mut Pistol, &mut Transform), Without<PistolSlide>>,
    mut slide: Query<&mut Transform, With<PistolSlide>>,
    mut flash: Query<&mut Visibility, With<PistolFlash>>,
) {
    let Ok((mut pistol, mut tf)) = pistol.single_mut() else { return };
    pistol.kick = (pistol.kick - time.delta_secs() * 7.0).max(0.0);
    if pistol.shots != m.shots {
        if m.shots > pistol.shots {
            pistol.kick = 1.0;
        }
        pistol.shots = m.shots;
    }
    let kick = pistol.kick;
    let dip = if m.reloading {
        ((1.0 - m.reload_left / RELOAD_TIME) * PI).sin().max(0.0)
    } else {
        0.0
    };
    let aim = sights.eased();
    let hip = 1.0 - aim;
    tf.translation = PISTOL_REST.lerp(PISTOL_AIMED, aim)
        + Vec3::new(0.0, (0.004 + 0.008 * hip) * kick - 0.16 * dip, 0.045 * kick);
    tf.rotation = Quat::from_euler(EulerRot::YXZ, 0.05 * hip, (0.07 + 0.09 * hip) * kick - 0.5 * dip, 0.25 * dip);
    if let Ok(mut slide) = slide.single_mut() {
        slide.translation.z = 0.045 * kick;
    }
    if let Ok(mut flash) = flash.single_mut() {
        *flash = if kick > 0.7 { Visibility::Inherited } else { Visibility::Hidden };
    }
}

// ---------------------------------------------------------------------------
// HUD construction
// ---------------------------------------------------------------------------

/// Keep the corner readouts and thumb controls at the edges of any screen shape.
fn place_hud(camera: Query<&Projection, With<HudCam>>, mut items: Query<(&FromEdge, &mut Transform)>) {
    let Ok(Projection::Orthographic(view)) = camera.single() else { return };
    let half_width = view.area.half_size().x;
    for (edge, mut tf) in &mut items {
        let x = edge.side * (half_width - edge.inset);
        if tf.translation.x != x {
            tf.translation.x = x;
        }
    }
}

fn text_font(font: &Handle<Font>, size: f32) -> TextFont {
    TextFont {
        font: font.clone(),
        font_size: size,
        ..default()
    }
}

#[allow(clippy::too_many_arguments)]
fn hud_text(
    commands: &mut Commands,
    font: &Handle<Font>,
    s: &str,
    size: f32,
    color: Color,
    x: f32,
    y: f32,
    marker: impl Bundle,
) {
    commands.spawn((
        Text2d::new(s),
        text_font(font, size),
        TextColor(color),
        Transform::from_xyz(x, y, 10.0),
        HudText(size),
        marker,
    ));
}

fn hud_sprite(commands: &mut Commands, color: Color, size: Vec2, pos: Vec2, z: f32, marker: impl Bundle) {
    commands.spawn((
        Sprite {
            color,
            custom_size: Some(size),
            ..default()
        },
        Transform::from_xyz(pos.x, pos.y, z),
        marker,
    ));
}

fn build_hud(commands: &mut Commands, font: &Handle<Font>) {
    let gold = Color::srgb(0.95, 0.85, 0.4);
    hud_text(commands, font, "0.00s", 38.0, gold, 0.0, 392.0, HudLabel(HudKind::Time));
    let left = |inset| (Anchor::CENTER_LEFT, FromEdge { side: -1.0, inset });
    let right = |inset| (Anchor::CENTER_RIGHT, FromEdge { side: 1.0, inset });
    hud_text(commands, font, "Shots: 0", 22.0, Color::WHITE, 0.0, 392.0, (HudLabel(HudKind::Shots), left(28.0)));
    hud_text(commands, font, "", 22.0, Color::WHITE, 0.0, 392.0, (HudLabel(HudKind::Remain), right(28.0)));
    hud_text(commands, font, "", 21.0, Color::srgb(1.0, 0.96, 0.8), 0.0, 352.0, HudLabel(HudKind::Status));
    hud_text(commands, font, "", 26.0, Color::srgb(1.0, 0.93, 0.6), 0.0, 350.0, (HudLabel(HudKind::Ammo), right(28.0)));
    hud_text(commands, font, "", 44.0, gold, 0.0, 130.0, Prompt);

    // Crosshair (two thin bars).
    hud_sprite(commands, Color::srgb(0.95, 0.95, 0.95), Vec2::new(26.0, 3.0), Vec2::ZERO, 10.0, Crosshair);
    hud_sprite(commands, Color::srgb(0.95, 0.95, 0.95), Vec2::new(3.0, 26.0), Vec2::ZERO, 10.0, Crosshair);

    // Health bar (top-left; shown only on stages with enemies).
    hud_sprite(
        commands,
        Color::srgba(0.0, 0.0, 0.0, 0.5),
        Vec2::new(HEALTH_W + 8.0, 34.0),
        Vec2::new(0.0, HEALTH_Y),
        8.0,
        (HealthBack, left(24.0)),
    );
    commands.spawn((
        Sprite {
            color: Color::srgb(0.3, 0.8, 0.35),
            custom_size: Some(Vec2::new(HEALTH_W, 26.0)),
            ..default()
        },
        Transform::from_xyz(0.0, HEALTH_Y, 8.5),
        Visibility::Hidden,
        HealthFill,
        left(28.0),
    ));

    // Full-screen damage vignette (alpha driven by hits).
    commands.spawn((
        Sprite {
            color: Color::srgba(0.7, 0.05, 0.05, 0.0),
            custom_size: Some(Vec2::new(3000.0, 1800.0)),
            ..default()
        },
        Transform::from_xyz(0.0, 0.0, 7.0),
        DamageFlash,
    ));

    // Match-control buttons.
    spawn_button(commands, font, Btn::Ready, Vec2::new(MATCH_BTN_XS[0], MATCH_BTN_Y), Vec2::new(BTN_W, BTN_H));
    spawn_button(commands, font, Btn::Stop, Vec2::new(MATCH_BTN_XS[1], MATCH_BTN_Y), Vec2::new(BTN_W, BTN_H));
    spawn_button(commands, font, Btn::Next, Vec2::new(MATCH_BTN_XS[2], MATCH_BTN_Y), Vec2::new(BTN_W, BTN_H));
    // FIRE button + RELOAD button (above it), under the right thumb.
    let thumb = |side| FromEdge { side, inset: 60.0 + FIRE_R };
    spawn_button(commands, font, Btn::Fire, Vec2::new(0.0, FIRE_Y), Vec2::splat(FIRE_R * 2.0)).insert(thumb(1.0));
    spawn_button(commands, font, Btn::Reload, Vec2::new(0.0, -92.0), Vec2::new(190.0, 92.0)).insert(thumb(1.0));

    // Move joystick (hidden until touched).
    hud_sprite(commands, Color::srgba(1.0, 1.0, 1.0, 0.12), Vec2::splat(JOY_R * 2.0), Vec2::new(0.0, FIRE_Y), 9.0, (JoyBase, thumb(-1.0)));
    hud_sprite(commands, Color::srgba(1.0, 1.0, 1.0, 0.28), Vec2::splat(70.0), Vec2::new(0.0, FIRE_Y), 9.5, JoyKnob);

    hud_text(commands, font, "", 17.0, Color::srgb(0.95, 0.96, 0.95), 0.0, -400.0, Hint);

    // Results overlay (hidden until a stage is scored).
    commands.spawn((
        Sprite {
            color: Color::srgba(0.05, 0.055, 0.065, 0.88),
            custom_size: Some(Vec2::new(900.0, 440.0)),
            ..default()
        },
        Transform::from_xyz(0.0, -24.0, 11.0),
        Visibility::Hidden,
        ResultPanel,
    ));
    commands.spawn((
        Text2d::new(""),
        text_font(font, 26.0),
        TextColor(Color::WHITE),
        Transform::from_xyz(0.0, -24.0, 12.0),
        Visibility::Hidden,
        ResultText,
    ));
}

fn spawn_button<'a>(
    commands: &'a mut Commands,
    font: &Handle<Font>,
    kind: Btn,
    pos: Vec2,
    size: Vec2,
) -> EntityCommands<'a> {
    let mut button = commands.spawn((
            Sprite {
                color: Color::srgb(0.3, 0.3, 0.35),
                custom_size: Some(size),
                ..default()
            },
            Transform::from_xyz(pos.x, pos.y, 9.0),
            Visibility::Hidden,
            TouchOnly,
            kind,
        ));
    button.with_children(|p| {
            p.spawn((
                Text2d::new(""),
                BtnLabel(kind),
                text_font(font, if kind == Btn::Fire { 44.0 } else { 34.0 }),
                TextColor(Color::WHITE),
                Transform::from_xyz(0.0, 0.0, 1.0),
            ));
        });
    button
}

// ---------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------

/// A browser takes the mouse back whenever the player presses Esc.
#[cfg(target_arch = "wasm32")]
fn mouse_was_released() -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .is_some_and(|d| d.pointer_lock_element().is_none())
}
#[cfg(not(target_arch = "wasm32"))]
fn mouse_was_released() -> bool {
    false
}

/// Whether to expect fingers before the player has touched anything.
#[cfg(target_arch = "wasm32")]
fn starts_with_touch() -> bool {
    web_sys::window()
        .and_then(|w| w.match_media("(hover: none) and (pointer: coarse)").ok().flatten())
        .is_some_and(|query| query.matches())
}
#[cfg(not(target_arch = "wasm32"))]
fn starts_with_touch() -> bool {
    cfg!(target_os = "android")
}

/// Clicking takes the mouse for aiming; Esc gives it back.
fn hold_mouse(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    touches: Res<Touches>,
    mut cursor: Query<&mut CursorOptions>,
    mut hands: ResMut<Hands>,
    mut m: ResMut<Match>,
) {
    let Ok(mut cursor) = cursor.single_mut() else { return };
    if touches.any_just_pressed() {
        hands.touch = true;
    }
    hands.asked += time.delta_secs();
    if hands.aiming {
        if keys.just_pressed(KeyCode::Escape) || (hands.asked > 1.0 && mouse_was_released()) {
            hands.aiming = false;
            cursor.grab_mode = CursorGrabMode::None;
            cursor.visible = true;
        }
    } else if mouse.just_pressed(MouseButton::Left) {
        hands.touch = false;
        hands.aiming = true;
        hands.asked = 0.0;
        cursor.grab_mode = CursorGrabMode::Locked;
        cursor.visible = false;
        if m.phase == Phase::Idle {
            m.make_ready();
        }
    }
}

/// Bring the sights up or down, with the zoom, and swap them for the crosshair.
fn raise_sights(
    time: Res<Time>,
    mouse: Res<ButtonInput<MouseButton>>,
    hands: Res<Hands>,
    m: Res<Match>,
    mut sights: ResMut<Sights>,
    mut view: Query<&mut Projection, With<Player>>,
    mut crosshair: Query<&mut Visibility, With<Crosshair>>,
) {
    let dt = time.delta_secs();
    sights.held += dt;
    if mouse.just_pressed(MouseButton::Right) {
        sights.was_up = sights.up;
        sights.up = true;
        sights.held = 0.0;
    }
    if mouse.just_released(MouseButton::Right) && (sights.was_up || sights.held > TAP_TIME) {
        sights.up = false;
    }
    if !hands.aiming || hands.touch || m.phase == Phase::Scored {
        sights.up = false;
    }
    let step = dt / AIM_TIME;
    let amount = (sights.amount + if sights.up && !m.reloading { step } else { -step }).clamp(0.0, 1.0);
    if amount == sights.amount {
        return;
    }
    sights.amount = amount;
    if let Ok(mut view) = view.single_mut() {
        if let Projection::Perspective(lens) = view.as_mut() {
            lens.fov = 2.0 * ((FIELD_OF_VIEW.to_radians() / 2.0).tan() / sights.zoom()).atan();
        }
    }
    for mut shown in &mut crosshair {
        shown.set_if_neq(if amount > 0.5 { Visibility::Hidden } else { Visibility::Inherited });
    }
}

#[allow(clippy::too_many_arguments)]
fn gather_input(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mouse_motion: Res<AccumulatedMouseMotion>,
    touches: Res<Touches>,
    hands: Res<Hands>,
    sights: Res<Sights>,
    hud_cam: Query<(&Camera, &GlobalTransform), With<HudCam>>,
    buttons: Query<(&Btn, &Transform, &Sprite, &Visibility)>,
    mut controls: ResMut<Controls>,
    mut pad: ResMut<TouchPad>,
    mut m: ResMut<Match>,
) {
    *controls = Controls::default();

    // ---- Desktop: keyboard + mouse ----
    let mut mv = Vec2::ZERO;
    if keys.pressed(KeyCode::KeyW) {
        mv.y += 1.0;
    }
    if keys.pressed(KeyCode::KeyS) {
        mv.y -= 1.0;
    }
    if keys.pressed(KeyCode::KeyA) {
        mv.x -= 1.0;
    }
    if keys.pressed(KeyCode::KeyD) {
        mv.x += 1.0;
    }
    if mv != Vec2::ZERO {
        controls.move_vec = mv.normalize();
    }
    // `asked` is 0 for the click that took the mouse, which shouldn't also fire.
    let aiming = hands.aiming && hands.asked > 0.0;
    if aiming {
        controls.look += Vec2::new(-mouse_motion.delta.x, -mouse_motion.delta.y) * 0.0022 / sights.zoom();
    }
    if aiming && mouse.just_pressed(MouseButton::Left) {
        controls.fire = true;
    }
    if keys.just_pressed(KeyCode::Space) {
        m.make_ready();
    }
    if keys.just_pressed(KeyCode::Enter) {
        m.stop();
    }
    if keys.just_pressed(KeyCode::KeyR) {
        m.reload();
    }
    if keys.just_pressed(KeyCode::KeyN) && m.phase != Phase::Running {
        m.next_stage();
    }

    // ---- Touch ----
    let Ok((cam, cam_tf)) = hud_cam.single() else { return };
    let to_world = |p: Vec2| cam.viewport_to_world_2d(cam_tf, p).ok();

    let hit_button = |world: Vec2| -> Option<Btn> {
        for (btn, tf, sprite, shown) in &buttons {
            if *shown == Visibility::Hidden {
                continue;
            }
            let c = tf.translation.truncate();
            let half = sprite.custom_size.unwrap_or(Vec2::new(BTN_W, BTN_H)) * 0.5;
            if (world.x - c.x).abs() <= half.x && (world.y - c.y).abs() <= half.y {
                return Some(*btn);
            }
        }
        None
    };

    for t in touches.iter_just_pressed() {
        let Some(world) = to_world(t.position()) else { continue };
        if let Some(btn) = hit_button(world) {
            match btn {
                Btn::Fire if m.phase == Phase::Running => controls.fire = true,
                Btn::Reload => m.reload(),
                Btn::Ready if matches!(m.phase, Phase::Idle | Phase::Scored) => m.make_ready(),
                Btn::Stop if m.phase == Phase::Running => m.stop(),
                Btn::Next if m.phase != Phase::Running => m.next_stage(),
                _ => {}
            }
            continue;
        }
        if m.phase == Phase::Idle {
            m.make_ready();
        }
        // Otherwise: left half = move stick, right half = look.
        if world.x < 0.0 && pad.move_id.is_none() {
            pad.move_id = Some(t.id());
            pad.move_origin = world;
            pad.move_world = world;
        } else if pad.look_id.is_none() {
            pad.look_id = Some(t.id());
            pad.look_last = world;
        }
    }

    for t in touches.iter() {
        let Some(world) = to_world(t.position()) else { continue };
        if pad.move_id == Some(t.id()) {
            pad.move_world = world;
            let d = (world - pad.move_origin) / JOY_R;
            controls.move_vec = Vec2::new(d.x.clamp(-1.0, 1.0), d.y.clamp(-1.0, 1.0));
        } else if pad.look_id == Some(t.id()) {
            let delta = world - pad.look_last;
            pad.look_last = world;
            controls.look += Vec2::new(-delta.x, delta.y) * 0.0022;
        }
    }
    for t in touches.iter_just_released() {
        if pad.move_id == Some(t.id()) {
            pad.move_id = None;
        }
        if pad.look_id == Some(t.id()) {
            pad.look_id = None;
        }
    }
}

fn apply_look_move(
    time: Res<Time>,
    controls: Res<Controls>,
    sights: Res<Sights>,
    mut q: Query<(&mut Transform, &mut Player)>,
) {
    let Ok((mut tf, mut player)) = q.single_mut() else { return };
    player.yaw += controls.look.x;
    player.pitch = (player.pitch + controls.look.y).clamp(-1.4, 1.4);

    let yaw_rot = Quat::from_rotation_y(player.yaw);
    let forward = yaw_rot * Vec3::NEG_Z;
    let right = yaw_rot * Vec3::X;
    let mut pos = tf.translation;
    pos += (forward * controls.move_vec.y + right * controls.move_vec.x)
        * MOVE_SPEED
        * (1.0 - 0.45 * sights.eased())
        * time.delta_secs();
    pos.x = pos.x.clamp(-BOUND_X, BOUND_X);
    pos.z = pos.z.clamp(BOUND_Z_FAR, BOUND_Z_NEAR);
    pos.y = EYE_H;
    tf.translation = pos;
    tf.rotation = Quat::from_euler(EulerRot::YXZ, player.yaw, player.pitch, 0.0);
}

fn fire_system(
    controls: Res<Controls>,
    hands: Res<Hands>,
    sights: Res<Sights>,
    mut m: ResMut<Match>,
    cam: Query<&GlobalTransform, With<Player>>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !controls.fire || m.phase != Phase::Running {
        return;
    }
    if m.reloading {
        return;
    }
    if m.ammo == 0 {
        m.dry_fire(); // click on an empty chamber
        return;
    }
    let Ok(gt) = cam.single() else { return };
    let origin = gt.translation();
    // A touch screen has no right button, so its shots don't stray.
    let spread = if hands.touch { 0.0 } else { HIP_SPREAD * (1.0 - sights.eased()) };
    let mut rng = rand::thread_rng();
    let stray = Vec2::from_angle(rng.gen_range(0.0..TAU)) * spread * rng.gen_range(0.0f32..1.0).sqrt();
    let dir = (*gt.forward() + gt.right() * stray.x + gt.up() * stray.y).normalize();
    let res = m.shoot(origin, dir);
    if res.on_target {
        let color = if res.bad {
            Color::srgb(0.85, 0.1, 0.1)
        } else {
            Color::srgb(0.05, 0.05, 0.05)
        };
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(0.035, 0.035, 0.01))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: color,
                unlit: true,
                ..default()
            })),
            Transform::from_translation(res.point + Vec3::new(0.0, 0.0, 0.034)),
            Hole,
        ));
    }
}

fn clock(time: Res<Time>, mut m: ResMut<Match>) {
    m.tick(time.delta_secs());
}

// ---------------------------------------------------------------------------
// Target meshes
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn spawn_targets(
    mut m: ResMut<Match>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    old: Query<Entity, With<TargetEntity>>,
    holes: Query<Entity, With<Hole>>,
    old_enemies: Query<Entity, With<EnemyRoot>>,
) {
    if m.clear_marks {
        for e in &holes {
            commands.entity(e).despawn();
        }
        m.clear_marks = false;
    }
    if !m.rebuild {
        return;
    }
    for e in &old {
        commands.entity(e).despawn();
    }
    for e in &holes {
        commands.entity(e).despawn();
    }
    for e in &old_enemies {
        commands.entity(e).despawn();
    }

    // The three printed zones from the outside in, plain and finished.
    let zones = [
        (Color::srgb(0.80, 0.67, 0.46), Color::srgb(0.27, 0.62, 0.34)),
        (Color::srgb(0.70, 0.55, 0.35), Color::srgb(0.22, 0.55, 0.29)),
        (Color::srgb(0.60, 0.45, 0.28), Color::srgb(0.17, 0.47, 0.24)),
    ]
    .map(|(plain, done)| (materials.add(plain), materials.add(done)));
    let steel_mat = materials.add(Color::srgb(0.50, 0.56, 0.64));
    let post_mat = materials.add(Color::srgb(0.30, 0.22, 0.15));
    let white = materials.add(Color::srgb(0.92, 0.92, 0.9));
    let red = materials.add(Color::srgb(0.6, 0.15, 0.15));

    for (i, t) in m.targets.iter().enumerate() {
        match t.kind {
            TKind::Paper => {
                let w = t.hw * 2.0;
                let h = t.hh * 2.0;
                spawn_quad(&mut commands, &mut meshes, &post_mat, Vec3::new(t.center.x, t.center.y / 2.0, t.center.z - 0.05), 0.05, t.center.y, 0.05);
                for (n, (plain, done)) in zones.iter().enumerate() {
                    let scale = [1.0, 0.7, 0.34][n];
                    commands.spawn((
                        Mesh3d(meshes.add(Cuboid::new(w * scale, h * scale, 0.03))),
                        MeshMaterial3d(plain.clone()),
                        Transform::from_translation(t.center + Vec3::Z * 0.01 * n as f32),
                        PaperZone { target: i, plain: plain.clone(), done: done.clone() },
                        TargetEntity,
                    ));
                }
                // two strokes that make a check mark
                for (x, y, length, turn) in [(-0.17, -0.09, 0.30, -0.75), (0.10, 0.03, 0.56, 0.75)] {
                    commands.spawn((
                        Mesh3d(meshes.add(Cuboid::new(w * length, 0.05, 0.01))),
                        MeshMaterial3d(white.clone()),
                        Transform::from_translation(t.center + Vec3::new(w * x, w * y, 0.045))
                            .with_rotation(Quat::from_rotation_z(turn)),
                        Visibility::Hidden,
                        DoneMark(i),
                        TargetEntity,
                    ));
                }
            }
            TKind::NoShoot => {
                let w = t.hw * 2.0;
                let h = t.hh * 2.0;
                spawn_quad(&mut commands, &mut meshes, &post_mat, Vec3::new(t.center.x, t.center.y / 2.0, t.center.z - 0.05), 0.05, t.center.y, 0.05);
                spawn_quad(&mut commands, &mut meshes, &red, t.center, w + 0.06, h + 0.06, 0.03);
                spawn_quad(&mut commands, &mut meshes, &white, t.center + Vec3::Z * 0.01, w, h, 0.04);
            }
            TKind::Steel => {
                // post
                commands.spawn((
                    Mesh3d(meshes.add(Cuboid::new(0.05, t.center.y, 0.05))),
                    MeshMaterial3d(post_mat.clone()),
                    Transform::from_xyz(t.center.x, t.center.y / 2.0, t.center.z),
                    TargetEntity,
                ));
                // plate (rotates when knocked down)
                commands.spawn((
                    Mesh3d(meshes.add(Cuboid::new(t.hw * 2.0, t.hw * 2.0, 0.05))),
                    MeshMaterial3d(steel_mat.clone()),
                    Transform::from_translation(t.center),
                    TargetEntity,
                    SteelPlate(i),
                ));
            }
        }
    }

    for (i, e) in m.enemies.iter().enumerate() {
        spawn_enemy(&mut commands, &mut meshes, &mut materials, i, e.center);
    }
    m.rebuild = false;
}

/// Build a gunman from primitive meshes (root at the feet).
fn spawn_enemy(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    idx: usize,
    center: Vec3, // torso centre
) {
    let skin = materials.add(Color::srgb(0.74, 0.56, 0.43));
    let trousers = materials.add(Color::srgb(0.30, 0.28, 0.25));
    let navy = materials.add(Color::srgb(0.10, 0.15, 0.28));
    let zip = materials.add(Color::srgb(0.60, 0.60, 0.62));
    let dark = materials.add(Color::srgb(0.08, 0.08, 0.09));
    let torso = materials.add(JACKET); // unique per enemy → tintable on hit
    let jacket = materials.add(JACKET);
    let flash_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.85, 0.4),
        emissive: LinearRgba::rgb(3.0, 2.4, 0.9),
        unlit: true,
        ..default()
    });

    commands
        .spawn((
            Transform::from_xyz(center.x, 0.0, center.z),
            Visibility::default(),
            EnemyRoot(idx),
        ))
        .with_children(|p| {
            // torso (hit zone, tintable)
            p.spawn((
                Mesh3d(meshes.add(Cuboid::new(0.5, 0.7, 0.3))),
                MeshMaterial3d(torso),
                Transform::from_xyz(0.0, 1.02, 0.0),
                EnemyTorso(idx),
            ));
            // head, and a ball cap
            p.spawn((
                Mesh3d(meshes.add(Sphere::new(0.17))),
                MeshMaterial3d(skin.clone()),
                Transform::from_xyz(0.0, 1.55, 0.0),
            ));
            p.spawn((
                Mesh3d(meshes.add(Sphere::new(0.18))),
                MeshMaterial3d(navy.clone()),
                Transform::from_xyz(0.0, 1.63, -0.01).with_scale(Vec3::new(1.0, 0.72, 1.0)),
            ));
            // boxes: material, position, size (toward +Z is toward the player)
            for (mat, pos, size) in [
                (&navy, [0.0, 1.63, 0.22], [0.24, 0.02, 0.18]),        // cap bill
                (&jacket, [0.0, 1.40, -0.01], [0.32, 0.10, 0.27]),     // collar
                (&zip, [0.0, 1.04, 0.155], [0.02, 0.62, 0.01]),        // zip
                (&dark, [0.0, 0.66, 0.0], [0.52, 0.07, 0.32]),         // belt
                (&trousers, [-0.13, 0.33, 0.0], [0.18, 0.66, 0.22]),   // legs
                (&trousers, [0.13, 0.33, 0.0], [0.18, 0.66, 0.22]),
                (&dark, [-0.13, 0.05, 0.03], [0.20, 0.12, 0.30]),      // boots
                (&dark, [0.13, 0.05, 0.03], [0.20, 0.12, 0.30]),
                (&jacket, [-0.32, 1.05, 0.0], [0.14, 0.55, 0.18]),     // arms
                (&jacket, [0.31, 1.00, 0.14], [0.14, 0.18, 0.46]),
                (&skin, [0.31, 1.00, 0.40], [0.10, 0.12, 0.10]),       // hand
                (&dark, [0.31, 1.05, 0.45], [0.05, 0.06, 0.24]),       // pistol
            ] {
                p.spawn((
                    Mesh3d(meshes.add(Cuboid::from_size(size.into()))),
                    MeshMaterial3d(mat.clone()),
                    Transform::from_translation(pos.into()),
                ));
            }
            p.spawn((
                Mesh3d(meshes.add(Cuboid::new(0.13, 0.13, 0.02))),
                MeshMaterial3d(flash_mat),
                Transform::from_xyz(0.31, 1.05, 0.59),
                Visibility::Hidden,
                EnemyFlash(idx),
            ));
        });
}

/// Strafe the gunmen, topple the dead ones, flash their muzzles, tint on hit.
#[allow(clippy::type_complexity)]
fn sync_enemies(
    m: Res<Match>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut roots: Query<(&EnemyRoot, &mut Transform)>,
    torsos: Query<(&EnemyTorso, &MeshMaterial3d<StandardMaterial>)>,
    mut flashes: Query<(&EnemyFlash, &mut Visibility)>,
) {
    for (root, mut tf) in &mut roots {
        let e = &m.enemies[root.0];
        tf.translation = Vec3::new(e.center.x, 0.0, e.center.z);
        tf.rotation = Quat::from_rotation_x(e.fall * -1.45); // topple backward on death
    }
    for (torso, mat) in &torsos {
        let e = &m.enemies[torso.0];
        if let Some(material) = materials.get_mut(&mat.0) {
            material.base_color = if e.hit_flash > 0.0 {
                Color::srgb(0.95, 0.2, 0.15)
            } else {
                JACKET
            };
        }
    }
    for (flash, mut vis) in &mut flashes {
        let e = &m.enemies[flash.0];
        *vis = if e.alive && e.flash > 0.0 {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
}

fn spawn_quad(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    mat: &Handle<StandardMaterial>,
    center: Vec3,
    w: f32,
    h: f32,
    depth: f32,
) {
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(w, h, depth))),
        MeshMaterial3d(mat.clone()),
        Transform::from_translation(center),
        TargetEntity,
    ));
}

/// Turn paper green, with a check mark, once it has its two hits.
fn sync_paper(
    m: Res<Match>,
    mut zones: Query<(&PaperZone, &mut MeshMaterial3d<StandardMaterial>)>,
    mut marks: Query<(&DoneMark, &mut Visibility)>,
) {
    let done = |i: usize| m.targets.get(i).is_some_and(|t| t.satisfied());
    for (zone, mut material) in &mut zones {
        let want = if done(zone.target) { &zone.done } else { &zone.plain };
        if material.0 != *want {
            material.0 = want.clone();
        }
    }
    for (mark, mut shown) in &mut marks {
        shown.set_if_neq(if done(mark.0) { Visibility::Inherited } else { Visibility::Hidden });
    }
}

/// Knocked-down steel tips back and drops.
fn sync_steel(m: Res<Match>, mut plates: Query<(&SteelPlate, &mut Transform)>) {
    for (plate, mut tf) in &mut plates {
        let t = &m.targets[plate.0];
        if t.down {
            tf.rotation = Quat::from_rotation_x(-1.3);
            tf.translation = t.center + Vec3::new(0.0, -t.hw, -t.hw);
        } else {
            tf.rotation = Quat::IDENTITY;
            tf.translation = t.center;
        }
    }
}

// ---------------------------------------------------------------------------
// HUD update
// ---------------------------------------------------------------------------

#[allow(clippy::type_complexity)]
fn hud(
    m: Res<Match>,
    pad: Res<TouchPad>,
    mut q: ParamSet<(
        Query<(&HudLabel, &mut Text2d)>,
        Query<(&BtnLabel, &mut Text2d)>,
        Query<(&mut Text2d, &mut Visibility), With<ResultText>>,
        Query<&mut Visibility, With<ResultPanel>>,
        Query<&mut Visibility, With<JoyBase>>,
        Query<(&mut Transform, &mut Visibility), With<JoyKnob>>,
    )>,
    joy: Query<&Transform, (With<JoyBase>, Without<JoyKnob>)>,
    hands: Res<Hands>,
    mut btn_sprites: Query<(&Btn, &mut Sprite)>,
) {
    let remaining = m.targets.iter().filter(|t| !t.satisfied()).count();
    for (label, mut text) in &mut q.p0() {
        text.0 = match label.0 {
            HudKind::Time => match m.phase {
                Phase::Waiting => "Stand by…".into(),
                _ => format!("{:.2}s", m.elapsed),
            },
            HudKind::Shots => format!("Shots: {}", m.shots),
            HudKind::Remain => match m.phase {
                Phase::Running | Phase::Waiting => format!("To go: {}", remaining),
                _ => String::new(),
            },
            HudKind::Status => m.status.clone(),
            HudKind::Ammo => match m.phase {
                Phase::Running if m.reloading => "Reloading…".into(),
                Phase::Running if m.ammo == 0 => "Empty: reload".into(),
                Phase::Running => format!("Ammo {} / {}", m.ammo, MAG_SIZE),
                _ => String::new(),
            },
        };
    }
    for (label, mut text) in &mut q.p1() {
        text.0 = match label.0 {
            Btn::Ready => "MAKE READY".into(),
            Btn::Stop => "STOP".into(),
            Btn::Next => "NEXT STAGE".into(),
            Btn::Fire => "FIRE".into(),
            Btn::Reload => "RELOAD".into(),
        };
    }
    for (kind, mut sprite) in &mut btn_sprites {
        sprite.color = button_color(*kind, btn_active(&m, *kind));
    }

    // Results overlay.
    let show = m.phase == Phase::Scored;
    let vis = if show { Visibility::Visible } else { Visibility::Hidden };
    if let Ok((mut text, mut v)) = q.p2().single_mut() {
        *v = vis;
        if show {
            text.0 = result_text(&m, hands.touch);
        }
    }
    if let Ok(mut v) = q.p3().single_mut() {
        *v = vis;
    }

    // Joystick visual.
    let active = pad.move_id.is_some();
    let jvis = if active { Visibility::Visible } else { Visibility::Hidden };
    if let Ok(mut v) = q.p4().single_mut() {
        *v = jvis;
    }
    if let Ok((mut tf, mut v)) = q.p5().single_mut() {
        *v = jvis;
        let center = joy.single().map_or(Vec2::ZERO, |t| t.translation.truncate());
        let push = if active { pad.move_world - pad.move_origin } else { Vec2::ZERO };
        let knob = center + push.clamp_length_max(JOY_R);
        tf.translation.x = knob.x;
        tf.translation.y = knob.y;
    }
}

/// The big prompt, the controls line, and which buttons show.
#[allow(clippy::type_complexity)]
fn prompts(
    m: Res<Match>,
    hands: Res<Hands>,
    mut texts: ParamSet<(Query<&mut Text2d, With<Prompt>>, Query<&mut Text2d, With<Hint>>)>,
    mut fonts: Query<(&mut TextFont, &HudText)>,
    mut buttons: Query<(&mut Visibility, Option<&Btn>), With<TouchOnly>>,
) {
    let prompt = match m.phase {
        Phase::Idle if hands.touch => "Tap to start",
        _ if hands.touch => "",
        Phase::Idle if hands.aiming => "Press SPACE for the buzzer",
        Phase::Idle => "Click to start",
        Phase::Running if !hands.aiming => "Click to take the mouse back",
        _ => "",
    };
    let hint = if hands.touch {
        "Left side: move     Right side: look"
    } else {
        "WASD move     Mouse look     Click fire     Right click aim     R reload     Enter stop early     Esc frees the mouse"
    };
    for mut text in &mut texts.p0() {
        if text.0 != prompt {
            text.0 = prompt.into();
        }
    }
    for mut text in &mut texts.p1() {
        if text.0 != hint {
            text.0 = hint.into();
        }
    }
    if hands.is_changed() {
        for (mut font, text) in &mut fonts {
            font.font_size = text.0 * if !hands.touch { 1.0 } else if text.0 < 20.0 { 1.9 } else { 1.3 };
        }
    }
    let between_runs = matches!(m.phase, Phase::Idle | Phase::Scored);
    for (mut shown, button) in &mut buttons {
        let useful = match button {
            Some(Btn::Ready | Btn::Next) => between_runs,
            Some(Btn::Stop) => m.phase == Phase::Running,
            _ => true,
        };
        shown.set_if_neq(if hands.touch && useful { Visibility::Visible } else { Visibility::Hidden });
    }
}

fn result_text(m: &Match, touch: bool) -> String {
    if m.failed {
        let time = m.result.map(|r| r.time).unwrap_or(0.0);
        return format!(
            "DOWNED\n\nThey got you at {:.2}s.\nPut them down first,\nthen clear the targets.\n\n{}",
            time,
            if touch { "Tap MAKE READY to retry." } else { "Press SPACE to retry." }
        );
    }
    let s = m.result.unwrap_or_default();
    let next = if touch { "Tap NEXT STAGE to go on." } else { "N: next stage     SPACE: shoot it again" };
    format!(
        "STAGE {} {}\n\nHits  A:{}  C:{}  D:{}\nMisses: {}    No-shoots: {}\nSteel: {}/{}\nPoints: {}    Time: {:.2}s\n\nHIT FACTOR  {:.2}\n\n{}",
        m.stage_num, if m.targets.iter().all(|t| t.satisfied()) { "CLEAR" } else { "RESULT" }, s.a, s.c, s.d, s.mikes, s.ns, s.steel_down, s.steel_total, s.points, s.time, s.hit_factor, next
    )
}

/// Health bar + damage vignette (only matters on stages with gunmen).
#[allow(clippy::type_complexity)]
fn health_hud(
    m: Res<Match>,
    mut fill: Query<(&mut Sprite, &mut Visibility), With<HealthFill>>,
    mut back: Query<&mut Visibility, (With<HealthBack>, Without<HealthFill>)>,
    mut flash: Query<&mut Sprite, (With<DamageFlash>, Without<HealthFill>)>,
) {
    let show = !m.enemies.is_empty();
    let frac = (m.hp as f32 / m.max_hp.max(1) as f32).clamp(0.0, 1.0);
    if let Ok((mut sprite, mut vis)) = fill.single_mut() {
        let w = (HEALTH_W * frac).max(0.001);
        sprite.custom_size = Some(Vec2::new(w, 26.0));
        sprite.color = Color::srgb(0.85 - 0.55 * frac, 0.2 + 0.6 * frac, 0.16 + 0.19 * frac);
        *vis = if show { Visibility::Visible } else { Visibility::Hidden };
    }
    if let Ok(mut vis) = back.single_mut() {
        *vis = if show { Visibility::Visible } else { Visibility::Hidden };
    }
    if let Ok(mut sprite) = flash.single_mut() {
        sprite.color = Color::srgba(0.7, 0.05, 0.05, m.damage_flash.clamp(0.0, 0.6));
    }
}

fn btn_active(m: &Match, kind: Btn) -> bool {
    match kind {
        Btn::Ready => matches!(m.phase, Phase::Idle | Phase::Scored),
        Btn::Stop => m.phase == Phase::Running,
        Btn::Fire => m.can_fire(),
        Btn::Reload => m.phase == Phase::Running && !m.reloading && m.ammo < MAG_SIZE,
        Btn::Next => m.phase != Phase::Running,
    }
}

fn button_color(kind: Btn, on: bool) -> Color {
    if !on {
        return Color::srgba(0.22, 0.22, 0.26, 0.6);
    }
    match kind {
        Btn::Ready => Color::srgb(0.30, 0.62, 0.38),
        Btn::Stop => Color::srgb(0.78, 0.30, 0.26),
        Btn::Next => Color::srgb(0.30, 0.50, 0.78),
        Btn::Fire => Color::srgb(0.85, 0.45, 0.2),
        Btn::Reload => Color::srgb(0.80, 0.70, 0.22),
    }
}

// ---------------------------------------------------------------------------
// Audio
// ---------------------------------------------------------------------------

fn play_pending_sounds(mut commands: Commands, assets: Res<AudioAssets>, mut m: ResMut<Match>) {
    if m.pending.is_empty() {
        return;
    }
    let sounds: Vec<Sfx> = m.pending.drain(..).collect();
    for sfx in sounds {
        play_sfx(&mut commands, &assets, sfx);
    }
}
