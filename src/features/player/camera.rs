//! First/third-person player camera orientation, movement basis vectors, and view/projection matrices.
//! Right-handed OpenGL convention (`+Y` up, initial `yaw = -PI/2` facing `-Z`).

use crate::core::math::{Mat4, Vec3};

const PITCH_LIMIT: f32 = std::f32::consts::FRAC_PI_2 - 0.01;

#[derive(Clone, Debug)]
pub struct Camera {
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y: f32,
    pub roll: f32,
    pub far_plane: f32,
}

impl Camera {
    pub fn new(position: Vec3) -> Self {
        Camera {
            position,
            yaw: -std::f32::consts::FRAC_PI_2,
            pitch: 0.0,
            fov_y: 70.0_f32.to_radians(),
            roll: 0.0,
            far_plane: 4096.0,
        }
    }

    /// Computes the camera far clip distance needed to keep terrain unclipped at `render_distance`.
    #[inline]
    pub fn far_plane_for_render_distance(render_distance: i32) -> f32 {
        // DLACZEGO: Przy RD 512 (8192 bloki, przekątna ~11585) stałe far=4096 ucinałoby odległe chunki,
        // a przy małych RD mniejszy far poprawia precyzję bufora głębi.
        (render_distance.max(2) as f32 * 16.0 * 1.5).clamp(512.0, 16384.0)
    }

    #[inline]
    pub fn set_far_plane_for_render_distance(&mut self, render_distance: i32) {
        self.far_plane = Self::far_plane_for_render_distance(render_distance);
    }

    pub fn rotate(&mut self, dyaw: f32, dpitch: f32) {
        self.yaw += dyaw;
        self.pitch = (self.pitch + dpitch).clamp(-PITCH_LIMIT, PITCH_LIMIT);
    }

    /// Full 3D forward direction (used for raycasting / looking).
    pub fn forward(&self) -> Vec3 {
        let cp = self.pitch.cos();
        Vec3::new(self.yaw.cos() * cp, self.pitch.sin(), self.yaw.sin() * cp).normalized()
    }

    /// Forward direction flattened onto the XZ plane (used for WASD movement).
    pub fn forward_flat(&self) -> Vec3 {
        Vec3::new(self.yaw.cos(), 0.0, self.yaw.sin()).normalized()
    }

    pub fn right_flat(&self) -> Vec3 {
        let f = self.forward_flat();
        f.cross(Vec3::new(0.0, 1.0, 0.0)).normalized()
    }

    pub fn right(&self) -> Vec3 {
        let f = self.forward();
        f.cross(Vec3::new(0.0, 1.0, 0.0)).normalized()
    }

    pub fn up(&self) -> Vec3 {
        let r = self.right();
        let f = self.forward();
        r.cross(f).normalized()
    }

    pub fn rolled_up(&self) -> Vec3 {
        let base_up = Vec3::new(0.0, 1.0, 0.0);
        if self.roll.abs() > 0.00001 {
            let right = self.right_flat();
            (base_up * self.roll.cos() + right * self.roll.sin()).normalized()
        } else {
            base_up
        }
    }

    pub fn view_matrix(&self) -> Mat4 {
        Mat4::look_to(self.position, self.forward(), self.rolled_up())
    }

    pub fn view_matrix_with_tilt(&self, shake_offset: Vec3, roll_rad: f32) -> Mat4 {
        let mut cam = self.clone();
        cam.position += shake_offset;
        cam.roll += roll_rad;
        cam.view_matrix()
    }

    pub fn projection_matrix(&self, aspect: f32) -> Mat4 {
        let effective_fov_y = if aspect > 0.0 && aspect < 1.0 {
            // DLACZEGO: W orientacji pionowej (aspect < 1.0) staly fov_y zweza kat widzenia poziomego;
            // rozszerzamy pionowy FOV, aby zachowac szerokosc pola widzenia bez tunelowania.
            (2.0 * ((self.fov_y * 0.5).tan() / aspect).atan()).min(115.0_f32.to_radians())
        } else {
            self.fov_y
        };
        Mat4::perspective(effective_fov_y, aspect, 0.05, self.far_plane)
    }
}

#[cfg(test)]
mod tests {
    use super::Camera;
    use crate::core::math::Vec3;

    #[test]
    fn far_plane_scales_for_512_chunk_render_distance() {
        let mut cam = Camera::new(Vec3::zero());
        cam.set_far_plane_for_render_distance(512);
        assert!(cam.far_plane >= 512.0 * 16.0 * 1.4, "far_plane={} must cover 512 chunks", cam.far_plane);
        let proj = cam.projection_matrix(16.0 / 9.0);
        let p = proj.transform_point(Vec3::new(0.0, 0.0, -8192.0));
        let ndc_z = p[2] / p[3];
        assert!(ndc_z >= -1.0 && ndc_z <= 1.0, "ndc_z={ndc_z} clipped at 8192 blocks");
    }

    #[test]
    fn portrait_aspect_widens_vertical_fov_while_landscape_preserves_fov_y() {
        let cam = Camera::new(Vec3::zero());
        let proj_land = cam.projection_matrix(16.0 / 9.0);
        let proj_square = cam.projection_matrix(1.0);
        let proj_port = cam.projection_matrix(9.0 / 16.0);

        // m[5] = 1 / tan(fov_y / 2); smaller m[5] means wider vertical FOV.
        assert!((proj_land.m[5] - proj_square.m[5]).abs() < 1e-5);
        assert!(proj_port.m[5] < proj_land.m[5]);
    }
}
