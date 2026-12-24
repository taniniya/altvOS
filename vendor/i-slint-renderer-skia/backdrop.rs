// Copyright © altvOS contributors
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

//! A static, opaque background made of smooth linear gradients. Sample their
//! composition once at mesh vertices instead of storing a full-screen layer.
use i_slint_core::Brush;
use skia_safe::{Color, Point, Vertices, vertices::VertexMode};
use std::cell::RefCell;

pub(super) struct BrushStack {
    layers: [Brush; 3],
    cached: RefCell<Option<([f32; 2], Vertices)>>,
}

impl BrushStack {
    pub fn new(layers: [Brush; 3]) -> Self {
        Self {
            layers,
            cached: Default::default(),
        }
    }

    pub fn mesh(&self, size: [f32; 2]) -> Vertices {
        let mut cached = self.cached.borrow_mut();
        if let Some((key, mesh)) = &*cached
            && *key == size
        {
            return mesh.clone();
        }
        let mesh = self.build(size);
        *cached = Some((size, mesh.clone()));
        mesh
    }

    fn build(&self, size: [f32; 2]) -> Vertices {
        // The narrowest transition in this artwork spans 47% of a gradient.
        // Sample more densely than its individual colour steps.
        const NX: u16 = 64;
        const NY: u16 = 36;
        let mut points = Vec::with_capacity((NX as usize + 1) * (NY as usize + 1));
        let mut indices = Vec::with_capacity(NX as usize * NY as usize * 6);
        for y in 0..=NY {
            for x in 0..=NX {
                points.push(Point::new(
                    size[0] * x as f32 / NX as f32,
                    size[1] * y as f32 / NY as f32,
                ));
                if x < NX && y < NY {
                    let i = y * (NX + 1) + x;
                    let j = i + NX + 1;
                    indices.extend_from_slice(&[i, j, i + 1, i + 1, j, j + 1]);
                }
            }
        }
        let mut rgb = vec![[0f32; 3]; points.len()];
        for layer in &self.layers {
            let Brush::LinearGradient(g) = layer else {
                continue;
            };
            let (a, b) = i_slint_core::graphics::line_for_angle(g.angle(), size.into());
            let v = b - a;
            let stops: Vec<_> = g
                .stops()
                .map(|stop| {
                    let c = stop.color.to_argb_f32();
                    (
                        stop.position,
                        [
                            c.red * c.alpha,
                            c.green * c.alpha,
                            c.blue * c.alpha,
                            c.alpha,
                        ],
                    )
                })
                .collect();
            if stops.is_empty() {
                continue;
            }
            for (p, dest) in points.iter().zip(&mut rgb) {
                let t = ((p.x - a.x) * v.x + (p.y - a.y) * v.y) / v.square_length();
                let next = stops.partition_point(|s| s.0 <= t);
                let (lo, l) = stops[next.saturating_sub(1)];
                let (hi, h) = stops[next.min(stops.len() - 1)];
                let f = if hi > lo { (t - lo) / (hi - lo) } else { 0. };
                let sample = |i: usize| l[i] + (h[i] - l[i]) * f;
                for (i, c) in dest.iter_mut().enumerate() {
                    *c = sample(i) + *c * (1. - sample(3));
                }
            }
        }
        let colors: Vec<_> = rgb
            .into_iter()
            .map(|pixel| {
                let [r, g, b] = pixel.map(|c| (c * 255.).round() as u8);
                Color::from_argb(255, r, g, b)
            })
            .collect();
        Vertices::new_copy(
            VertexMode::Triangles,
            &points,
            &points,
            &colors,
            Some(&indices),
        )
    }
}
