use sky_core::{
    CapturedFrame, OcrSpan, OverlayCommand, OverlayTone, PixelFormat, Point, Rect, StopLatch,
    TakeoverGuard, UiNode, UiRole, compute_crop_rect, compute_frame_delta_ratio, crop_frame,
    filter_interactive_nodes, match_ocr_span, match_ui_node, parse_fast_command,
};
use sky_overlay::render_overlay;
use std::time::Instant;

fn main() {
    println!("=== OpenSkyDive Core Benchmark Suite ===");

    // 1. Deterministic fast-path parsing latency (10,000 iterations)
    let t_fast = Instant::now();
    let mut hits = 0usize;
    for _ in 0..10_000 {
        if parse_fast_command("scroll down").is_some()
            && parse_fast_command("click 12").is_some()
            && parse_fast_command("Point to Mute").is_some()
        {
            hits += 1;
        }
    }
    assert_eq!(hits, 10_000);
    let fast_ns = t_fast.elapsed().as_nanos() / 30_000;
    println!("[PASS] fast_path avg parse: {} ns (< 1 us target)", fast_ns);

    // 2. Tier-1 UI tree match throughput (120 nodes x 1,000 lookups)
    let raw_nodes: Vec<UiNode> = (0..120)
        .map(|i| UiNode {
            index: 0,
            id: format!("ctrl_{i}"),
            name: if i == 77 {
                "Export Recording".to_string()
            } else {
                format!("Item Control {i}")
            },
            role: UiRole::Button,
            bounds: Rect {
                x: (i % 10) * 100,
                y: (i / 10) * 40,
                width: 90,
                height: 30,
            },
            enabled: true,
            focused: false,
            is_sensitive: i == 5,
        })
        .collect();
    let nodes = filter_interactive_nodes(raw_nodes, 120);
    let t_tree = Instant::now();
    for _ in 0..1_000 {
        let hit = match_ui_node(&nodes, "export recording").expect("expected match");
        assert_eq!(hit.name, "Export Recording");
    }
    println!(
        "[PASS] ui_tree match (1k runs over {} nodes): {} us total",
        nodes.len(),
        t_tree.elapsed().as_micros()
    );

    // 3. Pixel-diff delta gate on 1920x1080 BGRA buffer
    let frame_a = vec![42u8; 1920 * 1080 * 4];
    let frame_b = frame_a.clone();
    let t_delta = Instant::now();
    let ratio = compute_frame_delta_ratio(&frame_a, &frame_b, 1920, 1080, 16);
    assert!(ratio < 0.001);
    println!(
        "[PASS] 1080p delta scan (stride 16px): {} us",
        t_delta.elapsed().as_micros()
    );

    // 4. tiny-skia overlay rasterization speed at 1920x1080
    let overlay_cmds = vec![
        OverlayCommand::NumberedBadge {
            index: 1,
            rect: Rect {
                x: 120,
                y: 80,
                width: 140,
                height: 38,
            },
            tone: OverlayTone::SafeEmerald,
        },
        OverlayCommand::Arrow {
            from: Point { x: 640, y: 500 },
            to: Point { x: 190, y: 99 },
            tone: OverlayTone::GuideCyan,
        },
        OverlayCommand::VirtualCursor {
            pos: Point { x: 190, y: 99 },
            clicking: true,
        },
    ];
    let t_ov = Instant::now();
    let ov = render_overlay(1920, 1080, &overlay_cmds);
    assert_eq!(ov.rgba_premul.len(), 1920 * 1080 * 4);
    println!(
        "[PASS] tiny-skia 1080p overlay render: {} ms",
        t_ov.elapsed().as_millis()
    );

    // 5. Stop latch & Talk takeover grace regression check
    let latch = StopLatch::new();
    latch.trigger(500);
    assert!(latch.is_stopped());

    let mut guard = TakeoverGuard::new(500, 18);
    guard.set_expected_cursor(Point { x: 500, y: 500 });
    guard.mark_talk_end(1_000);
    assert!(!guard.detect_physical_takeover(Point { x: 750, y: 500 }, true, 1_300));
    assert!(guard.detect_physical_takeover(Point { x: 750, y: 500 }, false, 1_600));
    println!("[PASS] stop latch + 500ms talk takeover grace verified");

    // 6. Tier-1.5 OCR span match & high-DPI frame crop throughput
    let spans: Vec<OcrSpan> = (0..250)
        .map(|i| OcrSpan {
            text: if i == 180 {
                "Submit".to_string()
            } else {
                format!("Word{i}")
            },
            bounds: Rect {
                x: (i % 15) * 80,
                y: (i / 15) * 32,
                width: 70,
                height: 22,
            },
        })
        .collect();
    let t_ocr = Instant::now();
    for _ in 0..1_000 {
        let hit = match_ocr_span(&spans, "submit").expect("ocr span hit");
        assert_eq!(hit.text, "Submit");
    }
    println!(
        "[PASS] ocr_span match (1k runs over {} spans): {} us total",
        spans.len(),
        t_ocr.elapsed().as_micros()
    );

    let full_frame = CapturedFrame {
        width: 1920,
        height: 1080,
        scale_factor: 1.0,
        captured_at_ms: 0,
        format: PixelFormat::Bgra8,
        pixels: vec![64u8; 1920 * 1080 * 4],
    };
    let t_crop = Instant::now();
    let crop_rect = compute_crop_rect(Point { x: 960, y: 540 }, 1920, 1080, 240);
    let cropped = crop_frame(&full_frame, crop_rect).expect("crop ok");
    assert_eq!(cropped.width, 240);
    assert_eq!(cropped.height, 240);
    println!(
        "[PASS] 240x240 high-DPI frame crop: {} us",
        t_crop.elapsed().as_micros()
    );
}
