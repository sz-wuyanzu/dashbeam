//! Proportional screen-arrangement math with 100% parity against
//! `frontend/src/lib/kvm-layout.ts` (verified via shared `kvm-parity-vectors.json`).

use engine::{KvmEdge, KvmScreenMetrics};
use serde::{Deserialize, Serialize};

use super::types::KvmAlignDetent;

pub const MIN_SHARED_OVERLAP_RATIO: f64 = 0.25;
pub const MIN_SHARED_OVERLAP_PX: i32 = 160;
#[allow(dead_code)] // Shared TS↔Rust parity constant verified via `kvm-parity-vectors.json`.
pub const ALIGN_DETENT_THRESHOLD_PX: i32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogicalSize {
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenRect {
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpanRange {
    pub start: i32,
    pub end: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedSeam {
    pub remote_id: String,
    pub edge: KvmEdge,
    pub axis_pos: i32,
    pub overlap_start: i32,
    pub overlap_end: i32,
    pub active_start: i32,
    pub active_end: i32,
    pub dead_zones: Vec<SpanRange>,
}

#[allow(dead_code)] // Shared TS↔Rust parity types verified via `kvm-parity-vectors.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GuideOrientation {
    Horizontal,
    Vertical,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapGuide {
    pub orientation: GuideOrientation,
    pub position: f64,
    pub detent: KvmAlignDetent,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapResult {
    pub edge: KvmEdge,
    pub offset: i32,
    pub detent: Option<KvmAlignDetent>,
    pub guide: Option<SnapGuide>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrossingDirection {
    LocalToRemote,
    RemoteToLocal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrossingReason {
    Ok,
    CornerDeadZone,
    OutsideSeam,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LogicalPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrossingResult {
    pub allowed: bool,
    pub reason: CrossingReason,
    pub target_normalized: f64,
    pub target_point: LogicalPoint,
}

pub const fn is_vertical_edge(edge: KvmEdge) -> bool {
    matches!(edge, KvmEdge::Left | KvmEdge::Right)
}

/// JS-compatible `Math.round` (rounds half toward +infinity) for exact parity.
fn js_round(v: f64) -> i32 {
    (v + 0.5).floor() as i32
}

pub fn get_logical_size(metrics: KvmScreenMetrics) -> LogicalSize {
    let scale = if metrics.scale_factor.is_finite() && metrics.scale_factor > 0.0 {
        metrics.scale_factor
    } else {
        1.0
    };
    LogicalSize {
        width: js_round((metrics.width_px as f64) / scale).max(320),
        height: js_round((metrics.height_px as f64) / scale).max(240),
    }
}

pub fn clamp_offset_for_edge(
    local_size: LogicalSize,
    remote_size: LogicalSize,
    edge: KvmEdge,
    offset: f64,
) -> i32 {
    let local_span = if is_vertical_edge(edge) {
        local_size.height
    } else {
        local_size.width
    };
    let remote_span = if is_vertical_edge(edge) {
        remote_size.height
    } else {
        remote_size.width
    };
    let smaller = local_span.min(remote_span);
    let min_overlap = smaller
        .min(MIN_SHARED_OVERLAP_PX.max(js_round((smaller as f64) * MIN_SHARED_OVERLAP_RATIO)));
    let min_offset = (min_overlap - remote_span) as f64;
    let max_offset = (local_span - min_overlap) as f64;
    js_round(offset.clamp(min_offset, max_offset))
}

pub fn compute_local_rect(id: impl Into<String>, metrics: KvmScreenMetrics) -> ScreenRect {
    let size = get_logical_size(metrics);
    ScreenRect {
        id: id.into(),
        x: 0,
        y: 0,
        width: size.width,
        height: size.height,
    }
}

pub fn compute_remote_rect(
    local_size: LogicalSize,
    remote_id: impl Into<String>,
    remote_metrics: KvmScreenMetrics,
    edge: KvmEdge,
    offset: i32,
) -> ScreenRect {
    let size = get_logical_size(remote_metrics);
    let clamped = clamp_offset_for_edge(local_size, size, edge, offset as f64);
    let (x, y) = match edge {
        KvmEdge::Right => (local_size.width, clamped),
        KvmEdge::Left => (-size.width, clamped),
        KvmEdge::Bottom => (clamped, local_size.height),
        KvmEdge::Top => (clamped, -size.height),
    };
    ScreenRect {
        id: remote_id.into(),
        x,
        y,
        width: size.width,
        height: size.height,
    }
}

#[allow(dead_code)] // Shared TS↔Rust parity helper verified via `kvm-parity-vectors.json`.
pub fn aligned_offset_for_edge(
    local_size: LogicalSize,
    remote_size: LogicalSize,
    edge: KvmEdge,
    align: KvmAlignDetent,
) -> i32 {
    let local_span = if is_vertical_edge(edge) {
        local_size.height
    } else {
        local_size.width
    };
    let remote_span = if is_vertical_edge(edge) {
        remote_size.height
    } else {
        remote_size.width
    };
    let raw = match align {
        KvmAlignDetent::Start => 0.0,
        KvmAlignDetent::End => (local_span - remote_span) as f64,
        KvmAlignDetent::Center => js_round(((local_span - remote_span) as f64) / 2.0) as f64,
    };
    clamp_offset_for_edge(local_size, remote_size, edge, raw)
}

#[allow(dead_code)] // Shared TS↔Rust parity helper verified via `kvm-parity-vectors.json`.
pub fn snap_drag_position(
    local_rect: &ScreenRect,
    remote_size: LogicalSize,
    candidate_x: f64,
    candidate_y: f64,
    detent_threshold: i32,
) -> SnapResult {
    let local_center_x = (local_rect.x as f64) + (local_rect.width as f64) / 2.0;
    let local_center_y = (local_rect.y as f64) + (local_rect.height as f64) / 2.0;
    let remote_center_x = candidate_x + (remote_size.width as f64) / 2.0;
    let remote_center_y = candidate_y + (remote_size.height as f64) / 2.0;

    let norm_dx = (remote_center_x - local_center_x)
        / (((local_rect.width + remote_size.width) as f64) / 2.0);
    let norm_dy = (remote_center_y - local_center_y)
        / (((local_rect.height + remote_size.height) as f64) / 2.0);

    let edge = if norm_dx.abs() >= norm_dy.abs() {
        if norm_dx >= 0.0 {
            KvmEdge::Right
        } else {
            KvmEdge::Left
        }
    } else if norm_dy >= 0.0 {
        KvmEdge::Bottom
    } else {
        KvmEdge::Top
    };

    let raw_offset = if is_vertical_edge(edge) {
        candidate_y - (local_rect.y as f64)
    } else {
        candidate_x - (local_rect.x as f64)
    };

    let local_size = LogicalSize {
        width: local_rect.width,
        height: local_rect.height,
    };
    let clamped = clamp_offset_for_edge(local_size, remote_size, edge, raw_offset);

    let local_span = if is_vertical_edge(edge) {
        local_rect.height
    } else {
        local_rect.width
    };
    let remote_span = if is_vertical_edge(edge) {
        remote_size.height
    } else {
        remote_size.width
    };

    let start_offset = 0;
    let center_offset = js_round(((local_span - remote_span) as f64) / 2.0);
    let end_offset = local_span - remote_span;

    let candidates = [
        (
            KvmAlignDetent::Center,
            center_offset,
            if is_vertical_edge(edge) {
                (local_rect.y as f64) + (local_rect.height as f64) / 2.0
            } else {
                (local_rect.x as f64) + (local_rect.width as f64) / 2.0
            },
        ),
        (
            KvmAlignDetent::Start,
            start_offset,
            if is_vertical_edge(edge) {
                local_rect.y as f64
            } else {
                local_rect.x as f64
            },
        ),
        (
            KvmAlignDetent::End,
            end_offset,
            if is_vertical_edge(edge) {
                (local_rect.y + local_rect.height) as f64
            } else {
                (local_rect.x + local_rect.width) as f64
            },
        ),
    ];

    let mut best: Option<(KvmAlignDetent, i32, f64)> = None;
    let mut best_dist = i32::MAX;
    for candidate in candidates {
        let dist = (clamped - candidate.1).abs();
        if dist <= detent_threshold && dist < best_dist {
            best = Some(candidate);
            best_dist = dist;
        }
    }

    if let Some((detent, target, guide_pos)) = best {
        let snapped_offset = clamp_offset_for_edge(local_size, remote_size, edge, target as f64);
        let guide = SnapGuide {
            orientation: if is_vertical_edge(edge) {
                GuideOrientation::Horizontal
            } else {
                GuideOrientation::Vertical
            },
            position: guide_pos,
            detent,
        };
        SnapResult {
            edge,
            offset: snapped_offset,
            detent: Some(detent),
            guide: Some(guide),
        }
    } else {
        SnapResult {
            edge,
            offset: clamped,
            detent: None,
            guide: None,
        }
    }
}

pub fn compute_shared_seam(
    local_rect: &ScreenRect,
    remote_rect: &ScreenRect,
    edge: KvmEdge,
    corner_dead_zone_px: u32,
) -> SharedSeam {
    let vertical = is_vertical_edge(edge);
    let local_start = if vertical { local_rect.y } else { local_rect.x };
    let local_end = if vertical {
        local_rect.y + local_rect.height
    } else {
        local_rect.x + local_rect.width
    };
    let remote_start = if vertical {
        remote_rect.y
    } else {
        remote_rect.x
    };
    let remote_end = if vertical {
        remote_rect.y + remote_rect.height
    } else {
        remote_rect.x + remote_rect.width
    };

    let overlap_start = local_start.max(remote_start);
    let overlap_end = local_end.min(remote_end);

    let safe_dead_zone = (corner_dead_zone_px as i32)
        .min((local_end - local_start) / 4)
        .max(0);
    let local_safe_start = local_start + safe_dead_zone;
    let local_safe_end = local_end - safe_dead_zone;

    let active_start = overlap_start.max(local_safe_start);
    let active_end = overlap_end.min(local_safe_end);

    let mut dead_zones = Vec::new();
    if safe_dead_zone > 0 {
        let top_zone_end = overlap_end.min(local_safe_start);
        if overlap_start < top_zone_end {
            dead_zones.push(SpanRange {
                start: overlap_start,
                end: top_zone_end,
            });
        }
        let bottom_zone_start = overlap_start.max(local_safe_end);
        if bottom_zone_start < overlap_end {
            dead_zones.push(SpanRange {
                start: bottom_zone_start,
                end: overlap_end,
            });
        }
    }

    let axis_pos = match edge {
        KvmEdge::Right => local_rect.x + local_rect.width,
        KvmEdge::Left => local_rect.x,
        KvmEdge::Bottom => local_rect.y + local_rect.height,
        KvmEdge::Top => local_rect.y,
    };

    SharedSeam {
        remote_id: remote_rect.id.clone(),
        edge,
        axis_pos,
        overlap_start,
        overlap_end,
        active_start: active_start.min(active_end),
        active_end: active_start.max(active_end),
        dead_zones,
    }
}

pub fn evaluate_edge_crossing(
    local_rect: &ScreenRect,
    remote_rect: &ScreenRect,
    edge_on_local: KvmEdge,
    direction: CrossingDirection,
    cursor_axis_pos: f64,
    corner_dead_zone_px: u32,
) -> CrossingResult {
    let seam = compute_shared_seam(local_rect, remote_rect, edge_on_local, corner_dead_zone_px);
    let vertical = is_vertical_edge(edge_on_local);
    let target_rect = match direction {
        CrossingDirection::LocalToRemote => remote_rect,
        CrossingDirection::RemoteToLocal => local_rect,
    };
    let target_start = if vertical {
        target_rect.y as f64
    } else {
        target_rect.x as f64
    };
    let target_span = if vertical {
        target_rect.height as f64
    } else {
        target_rect.width as f64
    };

    let landing_on_axis =
        cursor_axis_pos.clamp(target_start + 12.0, target_start + target_span - 12.0);
    let target_normalized = if target_span > 0.0 {
        ((landing_on_axis - target_start) / target_span).clamp(0.0, 1.0)
    } else {
        0.5
    };

    let compute_point = |axis_coord: f64| -> LogicalPoint {
        let inset = 22.0;
        match direction {
            CrossingDirection::LocalToRemote => match edge_on_local {
                KvmEdge::Right => LogicalPoint {
                    x: (remote_rect.x as f64) + inset,
                    y: axis_coord,
                },
                KvmEdge::Left => LogicalPoint {
                    x: ((remote_rect.x + remote_rect.width) as f64) - inset,
                    y: axis_coord,
                },
                KvmEdge::Bottom => LogicalPoint {
                    x: axis_coord,
                    y: (remote_rect.y as f64) + inset,
                },
                KvmEdge::Top => LogicalPoint {
                    x: axis_coord,
                    y: ((remote_rect.y + remote_rect.height) as f64) - inset,
                },
            },
            CrossingDirection::RemoteToLocal => match edge_on_local {
                KvmEdge::Right => LogicalPoint {
                    x: ((local_rect.x + local_rect.width) as f64) - inset,
                    y: axis_coord,
                },
                KvmEdge::Left => LogicalPoint {
                    x: (local_rect.x as f64) + inset,
                    y: axis_coord,
                },
                KvmEdge::Bottom => LogicalPoint {
                    x: axis_coord,
                    y: ((local_rect.y + local_rect.height) as f64) - inset,
                },
                KvmEdge::Top => LogicalPoint {
                    x: axis_coord,
                    y: (local_rect.y as f64) + inset,
                },
            },
        }
    };

    if cursor_axis_pos < (seam.overlap_start as f64) || cursor_axis_pos > (seam.overlap_end as f64)
    {
        return CrossingResult {
            allowed: false,
            reason: CrossingReason::OutsideSeam,
            target_normalized,
            target_point: compute_point(landing_on_axis),
        };
    }

    let source_rect = match direction {
        CrossingDirection::LocalToRemote => local_rect,
        CrossingDirection::RemoteToLocal => remote_rect,
    };
    let source_start = if vertical {
        source_rect.y as f64
    } else {
        source_rect.x as f64
    };
    let source_end = if vertical {
        (source_rect.y + source_rect.height) as f64
    } else {
        (source_rect.x + source_rect.width) as f64
    };
    let effective_dead_zone = (corner_dead_zone_px as f64)
        .min(((source_end - source_start) / 4.0).floor())
        .max(0.0);

    if effective_dead_zone > 0.0
        && (cursor_axis_pos < source_start + effective_dead_zone
            || cursor_axis_pos > source_end - effective_dead_zone)
    {
        return CrossingResult {
            allowed: false,
            reason: CrossingReason::CornerDeadZone,
            target_normalized,
            target_point: compute_point(landing_on_axis),
        };
    }

    CrossingResult {
        allowed: true,
        reason: CrossingReason::Ok,
        target_normalized,
        target_point: compute_point(landing_on_axis),
    }
}

pub fn compute_parked_cursor_point(rect: &ScreenRect, inset: f64) -> LogicalPoint {
    LogicalPoint {
        x: (rect.x as f64) + ((rect.width as f64) - inset).max(8.0),
        y: (rect.y as f64) + ((rect.height as f64) - inset).max(8.0),
    }
}

/// Converts a crossing `target_normalized` + entry edge into normalized `(x, y)`
/// coordinates inside `[0.0, 1.0]` on the controlled screen.
pub fn entry_normalized_xy(entry_edge: KvmEdge, along_norm: f64) -> (f64, f64) {
    let t = along_norm.clamp(0.02, 0.98);
    match entry_edge {
        KvmEdge::Left => (0.015, t),
        KvmEdge::Right => (0.985, t),
        KvmEdge::Top => (t, 0.015),
        KvmEdge::Bottom => (t, 0.985),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kvm::types::DEFAULT_CORNER_DEAD_ZONE_PX;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ParityFile {
        logical_sizes: Vec<LogicalSizeCase>,
        snap_cases: Vec<SnapCase>,
        crossing_cases: Vec<CrossingCase>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct LogicalSizeCase {
        width_px: u32,
        height_px: u32,
        scale_factor: f64,
        expected_width: i32,
        expected_height: i32,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct SnapCase {
        local_w: i32,
        local_h: i32,
        remote_w: i32,
        remote_h: i32,
        candidate_x: f64,
        candidate_y: f64,
        expected_edge: KvmEdge,
        expected_offset: i32,
        expected_detent: Option<KvmAlignDetent>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct CrossingCase {
        local_w: i32,
        local_h: i32,
        remote_w: i32,
        remote_h: i32,
        edge: KvmEdge,
        offset: i32,
        direction: String,
        cursor_axis_pos: f64,
        dead_zone_px: u32,
        expected_allowed: bool,
        expected_reason: CrossingReason,
    }

    #[test]
    fn matches_shared_ts_parity_vectors() {
        let raw = include_str!("../../../frontend/src/lib/kvm-parity-vectors.json");
        let suite: ParityFile = serde_json::from_str(raw).expect("parse kvm parity vectors");

        for case in suite.logical_sizes {
            let size = get_logical_size(KvmScreenMetrics {
                width_px: case.width_px,
                height_px: case.height_px,
                scale_factor: case.scale_factor,
            });
            assert_eq!(size.width, case.expected_width);
            assert_eq!(size.height, case.expected_height);
        }

        for case in suite.snap_cases {
            let local = ScreenRect {
                id: "local".into(),
                x: 0,
                y: 0,
                width: case.local_w,
                height: case.local_h,
            };
            let snapped = snap_drag_position(
                &local,
                LogicalSize {
                    width: case.remote_w,
                    height: case.remote_h,
                },
                case.candidate_x,
                case.candidate_y,
                ALIGN_DETENT_THRESHOLD_PX,
            );
            assert_eq!(snapped.edge, case.expected_edge);
            assert_eq!(snapped.offset, case.expected_offset);
            assert_eq!(snapped.detent, case.expected_detent);
        }

        for case in suite.crossing_cases {
            let local = ScreenRect {
                id: "local".into(),
                x: 0,
                y: 0,
                width: case.local_w,
                height: case.local_h,
            };
            let remote = compute_remote_rect(
                LogicalSize {
                    width: case.local_w,
                    height: case.local_h,
                },
                "remote",
                KvmScreenMetrics {
                    width_px: case.remote_w as u32,
                    height_px: case.remote_h as u32,
                    scale_factor: 1.0,
                },
                case.edge,
                case.offset,
            );
            let dir = if case.direction == "local-to-remote" {
                CrossingDirection::LocalToRemote
            } else {
                CrossingDirection::RemoteToLocal
            };
            let res = evaluate_edge_crossing(
                &local,
                &remote,
                case.edge,
                dir,
                case.cursor_axis_pos,
                case.dead_zone_px,
            );
            assert_eq!(res.allowed, case.expected_allowed);
            assert_eq!(res.reason, case.expected_reason);
        }
    }

    #[test]
    fn parked_cursor_stays_visible_in_bottom_right_corner() {
        let rect = ScreenRect {
            id: "r".into(),
            x: 1512,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let p = compute_parked_cursor_point(&rect, 18.0);
        assert_eq!(p.x, 1512.0 + 1902.0);
        assert_eq!(p.y, 1062.0);
        assert_eq!(DEFAULT_CORNER_DEAD_ZONE_PX, 48);
    }
}
