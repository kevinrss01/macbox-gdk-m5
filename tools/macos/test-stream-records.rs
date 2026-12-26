#![allow(dead_code, unused_imports)]
pub mod cadence;
mod pipeline {
    pub use crate::cadence;
}
mod pages {
    // The writer only uses this in resolved(), which we don't exercise.
    pub(crate) fn pair_index_of(_: u32, _: Option<u32>) -> u32 {
        unreachable!()
    }
}
mod stream;
use std::io::Write;
use stream::*;
fn main() {
    let mut s = Stream::default();
    s.dispatch(1, [2; 3], (1, 1), &[1; 5], [4; 3]);
    s.barrier();
    s.copy((1, 2), (4, 5), 16);
    s.fill(1, 2, 64, 7);
    s.pass(&[], None, None, (16, 32), 1, 1);
    s.render_pipeline(1, 0);
    s.raster(1, 0, 1, [0.0; 3], 1);
    for n in 0..=16 {
        s.viewports(&vec![[1.; 6]; n]);
        s.scissors(&vec![[1; 4]; n]);
        s.vertex_buffers(&vec![(0, 1, 1, 32); n]);
        s.expand_rects_indirect(0, 1, 0, 16, 6, 4, 1, None, &vec![1; n]);
        s.barrier_resources(0, &vec![1; n]);
    }
    s.blend_color([1.; 4]);
    s.stencil_ref(1, 2);
    s.args(RenderStage::Fragment, (1, 1), &[1; 8]);
    s.draw(3, 0, 3, 1, 0);
    s.draw_indexed(3, 6, true, (1, 0), 1, 0, 0);
    s.draw_mesh([1; 3], [2; 3]);
    s.draw_geometry([1; 3], None, 3, 1, 0, 0, 0);
    s.indirect(Indirect::Draw { primitive: 3 }, (1, 0), 16, 2, None, 24);
    s.end_pass();
    s.upload(1, 0, 64, 1024, 2, 0, 0, [0; 3], [1; 3]);
    s.download(1, 0, 0, [0; 3], [1; 3], 1, 0, 64, 1024);
    s.copy_texture((1, 0, 0), [0; 3], [1; 3], (2, 0, 0), [0; 3]);
    s.sync_depth(0, 1, 2, 4, 4);
    s.clear_uav(1, 1, 0, 0, 0, [1; 4]);
    s.spatial_upscale(1, 2, [16; 2], [32; 2]);
    s.temporal_upscale(
        1, 2, 3, 4, 5, 6, [16; 2], [32; 2], [16; 2], [0.0; 2], [1.0; 2], 1.0, 0.0, [1.0; 4], 1,
    );
    s.resolve(1, 1, 0, 1, 0, 0, 0, false);
    s.fg_snapshot(1, 1, [16; 2], [1.0; 2], [1.0; 4], 0);
    s.fg_preui(1, [16; 2], 1);
    let params = MetalfxInterpolate {
        color: 1,
        prev_color: 2,
        depth: 3,
        motion: 4,
        ui: 5,
        output: 6,
        motion_scale: [1.; 2],
        jitter: [0.; 2],
        delta_time: 1.,
        near_plane: 1.,
        far_plane: 2.,
        fov_deg: 60.,
        aspect_ratio: 1.,
        reset_history: true,
        depth_reversed: false,
        ui_composited: false,
    };
    s.metalfx_interpolate(&params);
    let transfer = DetileUploadArgs {
        src_buf: 1,
        src_offset: 0,
        src_va: 0,
        src_len: 64,
        dst_tex: 2,
        kind: 0,
        elog2: 2,
        blog2: 8,
        bw_log2: 3,
        bh_log2: 3,
        in_tail: false,
        level: 0,
        slice: 0,
        pitch_blocks: 1,
        tail_x: 0,
        tail_y: 0,
        elem_w: 8,
        elem_h: 8,
        row_start: 0,
        dst_row_bytes: 32,
        origin: [0; 2],
        size: [8; 2],
        paged: false,
        page_off: 0,
    };
    s.detile_upload(&transfer);
    s.shadow_sync((1, 0), 0, 16, 2, 0, 3, None);
    s.drain(true);
    let mut seen = [false; 36];
    let mut out = std::io::stdout().lock();
    let mut words = s.words();
    while !words.is_empty() {
        let n = ((words[0] >> 16) & 65535) as usize;
        assert!(n > 0);
        let tag = (words[0] & 65535) as usize;
        seen[tag] = true;
        for (i, w) in words[..n].iter().enumerate() {
            // Zero all opaque payloads (including host addresses). Preserve
            // only headers and the counts used to validate variable records.
            let keep = i == 0 || i == 1 && matches!(tag, 9 | 10 | 22) || i == 6 && tag == 26;
            out.write_all(&if keep { *w } else { 0 }.to_ne_bytes())
                .unwrap();
        }
        words = &words[n..];
    }
    for (i, present) in seen.into_iter().enumerate() {
        assert_eq!(present, !matches!(i, 0 | 24), "opcode {i}");
    }
}
