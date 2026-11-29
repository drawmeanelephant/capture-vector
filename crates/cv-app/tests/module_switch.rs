//! Module switching must replace text atomically instead of painting an
//! exiting module's rows through the rows that replace them.

use cv_app::{SCENES, init};
use cv_widgets::harness::Harness;

fn scene(name: &str) -> Harness {
    let (_, f) = SCENES.iter().find(|(n, _)| *n == name).unwrap();
    let mut wb = init();
    f(&mut wb);
    Harness::new(wb)
}

fn intersection(a: [f32; 4], b: [f32; 4]) -> f32 {
    let w = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let h = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
}

fn overlapping_exit_texts(h: &Harness) -> Vec<String> {
    let texts: Vec<_> =
        h.rt.elements()
            .into_iter()
            .filter(|e| e.text.is_some() && e.path.contains("/body/") && !e.path.contains("/rail/"))
            .collect();
    let mut out = Vec::new();
    for old in texts.iter().filter(|e| e.exiting && e.opacity > 0.05) {
        for new in texts.iter().filter(|e| !e.exiting && e.opacity > 0.05) {
            let area = intersection(old.visible, new.visible);
            if area >= 4.0 && old.text != new.text {
                out.push(format!(
                    "exiting {:?} at {:?} overlaps new {:?} at {:?} by {area:.1}pt²",
                    old.text, old.visible, new.text, new.visible
                ));
            }
        }
    }
    out
}

#[test]
fn switching_modules_does_not_overlap_exiting_and_replacement_text() {
    let mut h = scene("pages");
    let (x, y) = h.rt.find("rail-outputs").expect("outputs rail item");
    h.rt.pointer_down(x, y);
    h.rt.pointer_up(x, y);
    h.rt.frame(0.0);

    assert_eq!(
        h.state().registry.get(h.state().active).unwrap().spec().id,
        "outputs"
    );
    let overlaps = overlapping_exit_texts(&h);
    assert!(overlaps.is_empty(), "{}", overlaps.join("\n"));
}
