//! Draws a game's frame with pooled Bevy entities. The game describes shapes;
//! the platform owns how they look. That includes the outlines: blue for
//! you, green for teammates, red for enemies, the same in every game.

use std::collections::HashMap;

use bevy::camera::ScalingMode;
use bevy::prelude::*;
use mehfil_abi::{role, shape};

use crate::Platform;

pub const OUTLINE_SELF: u32 = 0x4f9dffff;
pub const OUTLINE_TEAM: u32 = 0x3ddc84ff;
pub const OUTLINE_ENEMY: u32 = 0xff4d5eff;
/// Outline width in world units at the default zoom.
const OUTLINE_WIDTH: f32 = 3.5;

#[derive(Resource)]
pub struct DrawPool {
    entities: Vec<Entity>,
    circle: Handle<Mesh>,
    rect: Handle<Mesh>,
    materials: HashMap<u32, Handle<ColorMaterial>>,
    used: usize,
}

#[derive(Component)]
pub struct Pooled;

pub fn rgba(c: u32) -> Color {
    Color::srgba_u8((c >> 24) as u8, (c >> 16) as u8, (c >> 8) as u8, c as u8)
}

pub fn setup(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>) {
    commands.spawn((
        Camera2d,
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::FixedVertical {
                viewport_height: 1000.0,
            },
            ..OrthographicProjection::default_2d()
        }),
    ));
    commands.insert_resource(DrawPool {
        entities: Vec::new(),
        circle: meshes.add(Circle::new(0.5)),
        rect: meshes.add(Rectangle::new(1.0, 1.0)),
        materials: HashMap::new(),
        used: 0,
    });
    commands.insert_resource(ClearColor(rgba(0x0f1117ff)));
}

fn material(
    pool: &mut DrawPool,
    materials: &mut Assets<ColorMaterial>,
    color: u32,
) -> Handle<ColorMaterial> {
    pool.materials
        .entry(color)
        .or_insert_with(|| materials.add(ColorMaterial::from_color(rgba(color))))
        .clone()
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    mut commands: Commands,
    mut platform: NonSendMut<Platform>,
    mut pool: ResMut<DrawPool>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    mut clear: ResMut<ClearColor>,
    mut camera: Single<(&mut Transform, &mut Projection), (With<Camera2d>, Without<Pooled>)>,
    mut shapes: Query<
        (
            &mut Transform,
            &mut Mesh2d,
            &mut MeshMaterial2d<ColorMaterial>,
            &mut Visibility,
        ),
        With<Pooled>,
    >,
) {
    let mut wanted: Vec<(Handle<Mesh>, Handle<ColorMaterial>, Transform)> = Vec::new();

    if let Some(sim) = platform.sim.as_mut() {
        let local = sim.local as u32;
        if let Ok(frame) = sim.vm.render(local) {
            let h = frame.header;
            let (cam_tf, proj) = &mut *camera;
            cam_tf.translation.x = h.cam_x;
            cam_tf.translation.y = h.cam_y;
            if let Projection::Orthographic(o) = &mut **proj {
                let want = h.cam_height.max(100.0);
                if !matches!(o.scaling_mode, ScalingMode::FixedVertical { viewport_height } if viewport_height == want)
                {
                    o.scaling_mode = ScalingMode::FixedVertical {
                        viewport_height: want,
                    };
                }
            }
            let c = rgba(h.clear);
            if clear.0 != c {
                clear.0 = c;
            }
            let outline = OUTLINE_WIDTH * h.cam_height / 1000.0;
            let sprites = std::mem::take(&mut sim.vm.frame.sprites);
            for (i, cmd) in sprites.iter().enumerate() {
                let mesh = if cmd.shape == shape::RECT {
                    pool.rect.clone()
                } else {
                    pool.circle.clone()
                };
                // All outlines of a layer sit below all fills of that layer, so
                // a crowd reads as separate bodies inside one merged outline.
                let z = cmd.layer as f32 + i as f32 * 1e-5;
                let z_outline = cmd.layer as f32 - 0.5 + i as f32 * 1e-5;
                let rot = Quat::from_rotation_z(cmd.rot);
                let outline_color = match cmd.role {
                    role::SELF => Some(OUTLINE_SELF),
                    role::TEAM => Some(OUTLINE_TEAM),
                    role::ENEMY => Some(OUTLINE_ENEMY),
                    _ => None,
                };
                if let Some(oc) = outline_color {
                    let m = material(&mut pool, &mut materials, oc);
                    wanted.push((
                        mesh.clone(),
                        m,
                        Transform {
                            translation: Vec3::new(cmd.x, cmd.y, z_outline),
                            rotation: rot,
                            scale: Vec3::new(cmd.w + outline * 2.0, cmd.h + outline * 2.0, 1.0),
                        },
                    ));
                }
                let m = material(&mut pool, &mut materials, cmd.color);
                wanted.push((
                    mesh,
                    m,
                    Transform {
                        translation: Vec3::new(cmd.x, cmd.y, z),
                        rotation: rot,
                        scale: Vec3::new(cmd.w, cmd.h, 1.0),
                    },
                ));
            }
            sim.vm.frame.sprites = sprites;
        }
    }

    // Grow the pool; new entities show up next frame.
    while pool.entities.len() < wanted.len() {
        let e = commands
            .spawn((
                Pooled,
                Mesh2d(pool.circle.clone()),
                MeshMaterial2d(material(&mut pool, &mut materials, 0)),
                Transform::default(),
                Visibility::Hidden,
            ))
            .id();
        pool.entities.push(e);
    }

    let previously_used = pool.used;
    for (i, &e) in pool.entities.iter().enumerate() {
        let Ok((mut tf, mut mesh, mut mat, mut vis)) = shapes.get_mut(e) else {
            continue;
        };
        if let Some((m, c, t)) = wanted.get(i) {
            if mesh.0 != *m {
                mesh.0 = m.clone();
            }
            if mat.0 != *c {
                mat.0 = c.clone();
            }
            *tf = *t;
            if *vis != Visibility::Inherited {
                *vis = Visibility::Inherited;
            }
        } else if i < previously_used.max(wanted.len()) {
            *vis = Visibility::Hidden;
        }
    }
    pool.used = wanted.len();
}
