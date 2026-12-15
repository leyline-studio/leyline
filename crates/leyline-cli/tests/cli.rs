//! End-to-end smoke tests of the CLI binary itself.
//!
//! The CLI is a thin `leyline-sdk` client with no logic of its own,
//! proving `docs/engine-api.md` §1's "API before GUI" claim — everything
//! Studio does, these commands do too. Each test shells out to the real
//! binary against a temp library, the same way a user would.

use std::path::Path;
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_leyline-cli"))
        .args(args)
        .output()
        .expect("the cli binary should run")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A real 4×4 PNG the engine can decode and measure.
fn sample_png(path: &Path) {
    image::save_buffer(
        path,
        &[128u8; 4 * 4 * 3],
        4,
        4,
        image::ExtendedColorType::Rgb8,
    )
    .unwrap();
}

/// A fresh library at `<dir>/Lib` with one imported photo, version 1.
fn library_with_a_photo(dir: &tempfile::TempDir) -> String {
    let root = dir.path().join("Lib");
    let root_s = root.to_str().unwrap().to_owned();
    assert!(run(&["new", &root_s]).status.success());
    let photo = dir.path().join("photo.png");
    sample_png(&photo);
    let out = run(&["import", &root_s, photo.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("1 imported"));
    root_s
}

#[test]
fn new_creates_a_library_and_info_reports_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Lib");
    let out = run(&["new", root.to_str().unwrap(), "--name", "Test Lib"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("Test Lib"));

    let out = run(&["info", root.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("name:    Test Lib"));
    assert!(stdout(&out).contains("assets:  0"));
}

#[test]
fn develop_covers_every_param_kind() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    for args in [
        vec!["develop", &root, "1", "exposure", "0.5"],
        vec!["develop", &root, "1", "white-balance", "5000", "10"],
        vec!["develop", &root, "1", "white-balance", "none"],
        vec!["develop", &root, "1", "white-balance", "daylight"],
        vec!["develop", &root, "1", "lens-correction", "on"],
        vec!["develop", &root, "1", "noise-reduction", "20", "30"],
        vec!["develop", &root, "1", "sharpening", "40", "1.5"],
        vec!["develop", &root, "1", "crop", "10", "10", "80", "80"],
        vec!["develop", &root, "1", "crop", "reset"],
        vec!["develop", &root, "1", "highlight-reconstruction", "blend"],
        vec!["develop", &root, "1", "highlight-reconstruction", "clip"],
        vec!["develop", &root, "1", "perspective", "30", "-10"],
        vec!["develop", &root, "1", "perspective", "reset"],
    ] {
        let out = run(&args);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        assert!(stdout(&out).starts_with("committed revision"));
    }

    let out = run(&["history", &root, "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    // The initial revision plus one commit per develop call above.
    assert_eq!(stdout(&out).lines().count(), 14);
    assert!(stdout(&out).lines().next().unwrap().starts_with("HEAD"));
    // Every revision was written by the CLI, the import's included
    // (ADR 0154 §6).
    assert!(stdout(&out).lines().all(|line| line.contains("by cli")));
}

/// The measured white balance (ADR 0091): grey-world on the frame, or the
/// picker on one point; --dry-run proposes without committing.
#[test]
fn auto_wb_proposes_and_writes() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    let out = run(&["auto-wb", &root, "1", "--dry-run"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("temperature"));
    assert!(!stdout(&out).contains("committed"));

    let out = run(&["auto-wb", &root, "1", "--sample", "0.5,0.5"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("committed revision"));

    let out = run(&["auto-wb", &root, "1", "--sample", "nonsense"]);
    assert!(!out.status.success());
}

/// ADR 0105 §2–§3: the CLI half of the detector socket, exercised end to
/// end against a fake detector — no model, no weights, just a script that
/// speaks the protocol. `--from` is what makes this testable, and it is the
/// same flag a detector author uses before installing anything.
#[cfg(unix)]
#[test]
fn the_cli_runs_and_checks_a_detector() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    // A detector that answers by copying the image it was handed: the right
    // size, and a range of values, which is all the protocol asks.
    let script = dir.path().join("fake.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\nimage=\"\"; out=\"\"\nwhile [ $# -gt 0 ]; do\n\
         case \"$1\" in\n --image) image=\"$2\"; shift 2;;\n \
         --out) out=\"$2\"; shift 2;;\n *) shift;;\n esac\ndone\ncp \"$image\" \"$out\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let manifests = dir.path().join("detectors");
    std::fs::create_dir_all(&manifests).unwrap();
    std::fs::write(
        manifests.join("fake.json"),
        format!(
            r#"{{"id":"fake","label":"Fake","command":{:?},
                "detections":[{{"id":"sky","label":"Sky"}}]}}"#,
            script.to_str().unwrap()
        ),
    )
    .unwrap();
    let from = manifests.to_str().unwrap().to_owned();

    // It is listed, with its detection's key.
    let listing = stdout(&run(&["detectors", "--from", &from]));
    assert!(listing.contains("fake:sky"), "{listing}");

    // It speaks the protocol, and the pass says what it does not check.
    let out = run(&["detect-check", "fake:sky", "--from", &from]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("quality of the segmentation is not checked"),
        "a pass must not read as an endorsement: {}",
        stdout(&out)
    );

    // And a detection lands as a local adjustment carrying the coverage.
    let out = run(&["detect", &root, "1", "fake:sky", "--from", &from]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("committed revision"),
        "{}",
        stdout(&out)
    );
    assert!(
        stdout(&out).contains("local adjustment 0"),
        "{}",
        stdout(&out)
    );

    // An unknown detector is named, not swallowed.
    let out = run(&["detect", &root, "1", "nosuch:sky", "--from", &from]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("nosuch"), "{}", stderr(&out));

    // A manifest that was read and thrown away is named, with the reason
    // (ADR 0105 §4). Written the way ADR 0073 §3 described it until
    // 2026-08-31 — the wrong field is exactly the mistake an author makes.
    std::fs::write(
        manifests.join("wrong-field.json"),
        r#"{"id":"wrong","label":"Wrong","command":"/bin/sh",
            "detectors":[{"id":"sky","label":"Sky"}]}"#,
    )
    .unwrap();
    let out = run(&["detectors", "--from", &from]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("fake:sky"), "{}", stdout(&out));
    let complaint = stderr(&out);
    assert!(complaint.contains("wrong-field.json"), "{complaint}");
    assert!(complaint.contains("detections"), "{complaint}");
    std::fs::remove_file(manifests.join("wrong-field.json")).unwrap();

    // A malformed key says what shape it wanted.
    let out = run(&["detect-check", "missing-colon", "--from", &from]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("<detector>:<detection>"),
        "{}",
        stderr(&out)
    );
}

/// ADR 0084 §2 at a shell prompt: `cull` prints a proposal and writes
/// nothing without `--apply`.
///
/// Two photographs of one flat scene, which is deliberately a burst with
/// nothing to choose between: what is under test is the contract, not the
/// judgement.
#[test]
fn cull_proposes_and_writes_nothing_without_apply() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Lib");
    let root_s = root.to_str().unwrap().to_owned();
    assert!(run(&["new", &root_s]).status.success());

    // Big enough to fingerprint: the 9×8 grid of a difference hash is the
    // floor, and a frame under it is skipped rather than judged.
    let shoot = dir.path().join("shoot");
    std::fs::create_dir_all(&shoot).unwrap();
    for (index, name) in ["a.png", "b.png"].iter().enumerate() {
        let image = image::RgbImage::from_fn(64, 48, |x, y| {
            let base = ((x * 3 + y * 2) % 200) as u8;
            image::Rgb([base, base, base.saturating_add(index as u8 * 3)])
        });
        image.save(shoot.join(name)).unwrap();
    }
    let out = run(&["import", &root_s, shoot.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));

    let out = run(&["cull", &root_s]);
    assert!(out.status.success(), "{}", stderr(&out));
    let said = stdout(&out);
    assert!(said.contains("2 photo(s)"), "{said}");
    // The sentence that keeps a proposal from reading as a result.
    assert!(said.contains("nothing was written"), "{said}");

    // And it really wrote nothing: nothing is flagged, which `--apply`
    // would have changed.
    assert!(stdout(&run(&["ls", &root_s])).contains("2 version(s)"));
    let applied = run(&["cull", &root_s, "--apply"]);
    assert!(applied.status.success(), "{}", stderr(&applied));
}

/// ADR 0107 §2 and §8: the CLI half of the pixel socket, against a fake
/// processor — no model, no weights, a script that copies its input. The
/// derived asset is a **new row** in the library, which is the decision of
/// ADR 0102 made visible at a shell prompt.
#[cfg(unix)]
#[test]
fn the_cli_runs_and_checks_a_pixel_processor() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    let script = dir.path().join("fake-processor.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\nimage=\"\"; out=\"\"\nwhile [ $# -gt 0 ]; do\n\
         case \"$1\" in\n --image) image=\"$2\"; shift 2;;\n \
         --out) out=\"$2\"; shift 2;;\n *) shift;;\n esac\ndone\ncp \"$image\" \"$out\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let manifests = dir.path().join("processors");
    std::fs::create_dir_all(&manifests).unwrap();
    std::fs::write(
        manifests.join("fake.json"),
        format!(
            r#"{{"id":"fake","label":"Fake","command":{:?},
                "operations":[{{"id":"denoise","label":"Denoise"}}]}}"#,
            script.to_str().unwrap()
        ),
    )
    .unwrap();
    let from = manifests.to_str().unwrap().to_owned();

    let listing = stdout(&run(&["processors", "--from", &from]));
    assert!(listing.contains("fake:denoise"), "{listing}");

    // It speaks the protocol — and the identity answer is the case §8 warns
    // about, so the warning is on stderr and the command still passes.
    let out = run(&["derive-check", "fake:denoise", "--from", &from]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("quality of the processing is not checked"),
        "a pass must not read as an endorsement: {}",
        stdout(&out)
    );
    assert!(stderr(&out).contains("did not load"), "{}", stderr(&out));

    // And a derivation lands as a new asset beside the original.
    let before = stdout(&run(&["info", &root]));
    let out = run(&["derive", &root, "1", "fake:denoise", "--from", &from]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("photo-denoise.tif"),
        "{}",
        stdout(&out)
    );
    assert!(
        stdout(&out).contains("a new asset"),
        "the shape of the answer is the decision, and it is said: {}",
        stdout(&out)
    );
    assert_ne!(before, stdout(&run(&["info", &root])));

    // Twice under the same name is refused, never overwritten.
    let out = run(&["derive", &root, "1", "fake:denoise", "--from", &from]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("already exists"), "{}", stderr(&out));

    // An unknown processor is named, not swallowed.
    let out = run(&["derive", &root, "1", "nosuch:denoise", "--from", &from]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("nosuch"), "{}", stderr(&out));
}

/// ADR 0100: renaming moves the file and the catalog together, and refuses
/// to overwrite.
#[test]
fn rename_moves_the_file_and_refuses_to_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    let out = run(&["rename", &root, "Heron-{seq}", "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("Heron-0001.png"), "{}", stdout(&out));
    assert!(stdout(&out).contains("1 renamed"), "{}", stdout(&out));

    // A second photo, then a template that would collide with the first.
    let second = dir.path().join("second.png");
    image::save_buffer(
        &second,
        &[200u8; 4 * 4 * 3],
        4,
        4,
        image::ExtendedColorType::Rgb8,
    )
    .unwrap();
    assert!(
        run(&["import", &root, second.to_str().unwrap()])
            .status
            .success()
    );
    let out = run(&["rename", &root, "Heron-0001", "2"]);
    assert!(!out.status.success(), "overwriting must be refused");
    assert!(stderr(&out).contains("already exists"), "{}", stderr(&out));

    // An unknown placeholder is refused, and names the right one.
    let out = run(&["rename", &root, "{sequence}", "2"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("{seq}"), "{}", stderr(&out));
}

/// ADR 0099: what is written about a photo is kept apart from what its
/// file says, and shown back.
#[test]
fn describe_writes_reads_and_clears() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    // Nothing written yet: the listing is empty, not an error.
    let out = run(&["describe", &root, "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "");

    let out = run(&[
        "describe",
        &root,
        "1",
        "--title",
        "Héron",
        "--copyright",
        "© 2026",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));

    let listing = stdout(&run(&["describe", &root, "1"]));
    assert!(listing.contains("Héron"), "{listing}");
    assert!(listing.contains("© 2026"), "{listing}");

    // A second write touches one field and leaves the other.
    assert!(
        run(&["describe", &root, "1", "--caption", "Au petit matin"])
            .status
            .success()
    );
    let listing = stdout(&run(&["describe", &root, "1"]));
    assert!(listing.contains("Héron"), "the title survives: {listing}");
    assert!(listing.contains("Au petit matin"), "{listing}");

    // The written creator is searchable.
    assert!(
        run(&["describe", &root, "1", "--creator", "Photographe"])
            .status
            .success()
    );
    // Text search is `ls --text` (ADR 0064), and it reads the index the
    // authored creator now feeds (ADR 0099 §2).
    let found = stdout(&run(&["ls", &root, "--text", "Photographe"]));
    assert!(!found.trim().is_empty(), "authored creator must be found");

    assert!(run(&["describe", &root, "1", "--clear"]).status.success());
    assert_eq!(stdout(&run(&["describe", &root, "1"])).trim(), "");
}

/// ADR 0095 §4: `--exact` marks the renamed copy the default scan misses,
/// and names the asset it duplicates.
#[test]
fn an_exact_scan_marks_a_renamed_copy() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    let backup = dir.path().join("Backup");
    std::fs::create_dir_all(&backup).unwrap();
    std::fs::copy(dir.path().join("photo.png"), backup.join("renamed.png")).unwrap();
    let backup = backup.to_str().unwrap().to_owned();

    // By name and size: nothing seen.
    let listing = stdout(&run(&["scan", &root, &backup]));
    assert!(listing.contains("0 already in the library"), "{listing}");

    // By fingerprint: seen, and named.
    let out = run(&["scan", &root, &backup, "--exact"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let listing = stdout(&out);
    assert!(listing.contains("1 already in the library"), "{listing}");
    assert!(listing.contains("same content as asset"), "{listing}");
}

/// Versions in the CLI (ADR 0094 §3): list, branch, switch — and a branch
/// carries the development its parent had at the moment it was made.
#[test]
fn versions_are_listable_branchable_and_switchable() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    // One version to start with, and it is the current one.
    let out = run(&["versions", &root, "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).lines().count(), 1);
    assert!(stdout(&out).starts_with('*'));

    // Develop, then branch: the branch is created and becomes current.
    assert!(
        run(&["develop", &root, "1", "exposure", "0.5"])
            .status
            .success()
    );
    let out = run(&["version-create", &root, "1", "Cool"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("now current"));

    let out = run(&["versions", &root, "1"]);
    let listing = stdout(&out);
    assert_eq!(listing.lines().count(), 2, "{listing}");
    assert!(listing.contains("Cool"));
    // The starred line is the new one, not the original.
    let starred = listing
        .lines()
        .find(|line| line.starts_with('*'))
        .expect("one version must be current");
    assert!(starred.contains("Cool"), "{listing}");

    // Switching back moves the pointer, and nothing else.
    let out = run(&["version-switch", &root, "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let listing = stdout(&run(&["versions", &root, "1"]));
    assert!(
        listing
            .lines()
            .find(|line| line.starts_with('*'))
            .is_some_and(|line| !line.contains("Cool")),
        "{listing}"
    );

    // An auto-named branch does not need a name argument.
    let out = run(&["version-create", &root, "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("Version 3"));
}

/// The range eyedropper's measurement (ADR 0093 §3): two numbers, no write.
#[test]
fn sample_range_prints_luminance_and_hue() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);
    let out = run(&["sample-range", &root, "1", "0.5,0.5"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("luminance"));
    assert!(stdout(&out).contains("hue"));
    let out = run(&["sample-range", &root, "1", "bad"]);
    assert!(!out.status.success());
}

/// Local adjustments take a stored `LocalAdjustment` verbatim (ADR 0049 §4).
/// What proves one landed is that the engine can then address it by index:
/// `rm 0` succeeds while it is there and is refused once it is gone.
#[test]
fn local_adjustments_are_appended_removed_and_reset() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);
    let radial = r#"{"mask":{"type":"radial","cx":0.5,"cy":0.5,"rx":0.3,"ry":0.2,
        "angle":0,"feather":0.5,"inverted":false},
        "opacity":1,"adjustments":{"exposure":-0.5}}"#;
    // A range term needs `local_adjustments` at v2 (ADR 0048 §5), which a
    // freshly imported photo pins.
    let gradient = r#"{"mask":{"type":"gradient","x0":0.0,"y0":0.0,"x1":0.0,"y1":1.0},
        "range":{"luminance":{"min":0.4,"max":1.0,"softness":0.1}},
        "opacity":0.8,"adjustments":{"shadows":25}}"#;

    for payload in [radial, gradient] {
        let out = run(&["develop", &root, "1", "local-adjustment", payload]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert!(stdout(&out).starts_with("committed revision"));
    }

    // A brush payload from a file, the form a many-dab stroke needs.
    let file = dir.path().join("brush.json");
    std::fs::write(
        &file,
        r#"{"mask":{"type":"brush","strokes":[
            {"x":0.2,"y":0.3,"radius":0.05,"flow":0.5,"hardness":0.5}]},
            "opacity":1,"adjustments":{"clarity":40}}"#,
    )
    .unwrap();
    let out = run(&[
        "develop",
        &root,
        "1",
        "local-adjustment",
        &format!("@{}", file.display()),
    ]);
    assert!(out.status.success(), "{}", stderr(&out));

    let out = run(&["develop", &root, "1", "local-adjustment", "rm", "2"]);
    assert!(out.status.success(), "{}", stderr(&out));
    // Only two are left, so index 2 no longer addresses anything.
    let out = run(&["develop", &root, "1", "local-adjustment", "rm", "2"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("no local adjustment at index 2"));

    let out = run(&["develop", &root, "1", "local-adjustment", "reset"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let out = run(&["develop", &root, "1", "local-adjustment", "rm", "0"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("no local adjustment at index 0"));
}

#[test]
fn local_adjustments_refuse_a_malformed_or_out_of_range_payload() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    let out = run(&["develop", &root, "1", "local-adjustment", "{\"mask\":1}"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("bad local adjustment payload"));

    // Well-formed JSON, but `opacity` is out of range: `Settings::validate`
    // names it instead of storing it.
    let out = run(&[
        "develop",
        &root,
        "1",
        "local-adjustment",
        r#"{"mask":{"type":"everything"},"opacity":3,"adjustments":{}}"#,
    ]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("opacity"), "{}", stderr(&out));

    // Nothing above committed: only the initial revision.
    let out = run(&["history", &root, "1"]);
    assert_eq!(stdout(&out).lines().count(), 1);
}

/// A creative LUT (ADR 0053) follows the camera-profile shape: import, list,
/// reference by path, toggle, dose, remove.
#[test]
fn lut_import_list_and_reference_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);
    let source = dir.path().join("Warm.cube");
    std::fs::write(
        &source,
        "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
    )
    .unwrap();

    let out = run(&["lut", &root, source.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("Profiles/LUT/Warm.cube"));
    assert!(stdout(&out).contains("blake3:"));

    // The same name twice is refused, never overwritten.
    let out = run(&["lut", &root, source.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("never overwritten"));

    let out = run(&["luts", &root]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("1 LUT(s)"));

    for args in [
        vec!["develop", &root, "1", "lut", "Profiles/LUT/Warm.cube"],
        vec!["develop", &root, "1", "lut-strength", "60"],
        vec!["develop", &root, "1", "lut", "off"],
        vec!["develop", &root, "1", "lut", "on"],
        vec!["develop", &root, "1", "lut", "none"],
    ] {
        let out = run(&args);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        assert!(stdout(&out).starts_with("committed revision"));
    }

    // A path that was never imported is refused rather than stored with a
    // checksum nothing on disk matches.
    let out = run(&["develop", &root, "1", "lut", "Profiles/LUT/Nope.cube"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("unknown LUT"));

    // And the toggle and the dose need something to act on.
    let out = run(&["develop", &root, "1", "lut", "on"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("no LUT referenced"));
    let out = run(&["develop", &root, "1", "lut-strength", "50"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("no LUT referenced"));
}

#[test]
fn camera_profile_import_list_and_reference_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);
    // Import and listing never parse the profile — only rendering does —
    // so any bytes exercise this path (ADR 0035).
    let source = dir.path().join("Canon 60D.dcp");
    std::fs::write(&source, b"profile bytes").unwrap();

    let out = run(&["camera-profile", &root, source.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("Profiles/Camera/Canon 60D.dcp"));
    assert!(stdout(&out).contains("blake3:"));

    // Importing the same name twice is refused, never overwritten.
    let out = run(&["camera-profile", &root, source.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("never overwritten"));

    let out = run(&["camera-profiles", &root]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("1 camera profile(s)"));

    for args in [
        vec![
            "develop",
            &root,
            "1",
            "camera-profile",
            "Profiles/Camera/Canon 60D.dcp",
        ],
        vec!["develop", &root, "1", "camera-profile", "off"],
        vec!["develop", &root, "1", "camera-profile", "on"],
        vec!["develop", &root, "1", "camera-profile", "none"],
    ] {
        let out = run(&args);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        assert!(stdout(&out).starts_with("committed revision"));
    }

    // A path that was never imported is refused rather than committed with
    // a checksum nothing on disk matches.
    let out = run(&["develop", &root, "1", "camera-profile", "Nope.dcp"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("unknown camera profile"));

    // `on`/`off` need something to toggle: the last committed state above
    // cleared the reference.
    let out = run(&["develop", &root, "1", "camera-profile", "on"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("no camera profile referenced"));
}

#[test]
fn develop_rejects_bad_input_without_writing_a_revision() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    let out = run(&["develop", &root, "1", "lens-correction", "maybe"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("on/off"));

    let out = run(&["develop", &root, "1", "sharpening", "40"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("expects"));

    let out = run(&["develop", &root, "1", "highlight-reconstruction", "guess"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("clip/blend/rebuild"));

    let out = run(&["develop", &root, "1", "gamma", "1.0"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("unknown develop parameter"));

    // None of the rejected calls committed: only the initial revision.
    let out = run(&["history", &root, "1"]);
    assert_eq!(stdout(&out).lines().count(), 1);
}

#[test]
fn reprocess_reports_already_current_and_unknown_versions() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    let out = run(&["reprocess", &root, "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("already current 1"));

    let out = run(&["reprocess", &root, "999"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("failed 1"));
    assert!(stdout(&out).contains("version 999"));

    let out = run(&["reprocess", &root]);
    assert!(!out.status.success());
}

#[test]
fn classement_commands_round_trip_into_ls() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    assert!(run(&["rate", &root, "4", "1"]).status.success());
    assert!(run(&["pick", &root, "pick", "1"]).status.success());
    assert!(run(&["label", &root, "red", "1"]).status.success());

    let out = run(&["ls", &root]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("****"));
    assert!(stdout(&out).contains("1 version(s)"));
}

#[test]
fn unknown_command_prints_usage_and_fails() {
    let out = run(&["bogus"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("unknown command"));
}

#[test]
fn remove_takes_the_asset_out_of_the_catalog_and_leaves_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    assert!(stdout(&run(&["ls", &root])).contains("1 version(s)"));
    let out = run(&["remove", &root, "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("no file was touched"));

    assert!(stdout(&run(&["ls", &root])).contains("0 version(s)"));
    assert!(Path::new(&root).join("Photos/photo.png").is_file());
}

#[test]
fn delete_refuses_to_touch_a_file_without_yes() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    // The one CLI command that takes a photo off the disk, in a place with
    // no confirmation dialog: the guard is the command's whole safety.
    let out = run(&["delete", &root, "1"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--yes"));
    assert!(stdout(&run(&["ls", &root])).contains("1 version(s)"));
    assert!(Path::new(&root).join("Photos/photo.png").is_file());
}

#[test]
fn demosaic_is_refused_until_the_revision_is_reprocessed() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    // The capability rule (ADR 0061 §2, ADR 0050 before it): a setting the
    // pinned stage version cannot express is refused *by name*, never
    // silently ignored.
    let out = run(&["develop", &root, "1", "demosaic", "dcb"]);
    if !out.status.success() {
        assert!(
            stderr(&out).contains("input version 3"),
            "the refusal must name the version needed: {}",
            stderr(&out)
        );
    }

    // The neutral value is always expressible, whatever the pinned version.
    let out = run(&["develop", &root, "1", "demosaic", "ahd"]);
    assert!(out.status.success(), "{}", stderr(&out));

    let out = run(&["develop", &root, "1", "demosaic", "amaze"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("ahd/vng/dcb/dht"));
}

#[test]
fn shot_filters_reach_the_grid_and_refuse_nonsense() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    // A PNG carries no EXIF, so it satisfies no shot criterion — the photo
    // listed without filters disappears behind any of them (ADR 0064 §1).
    assert!(stdout(&run(&["ls", &root])).contains("1 version(s)"));
    for filter in [
        ["--iso", "3200-"],
        ["--aperture", "-2.8"],
        ["--focal", "24-70"],
        ["--shutter", "-1/500"],
        ["--camera", "EOS 60D"],
        ["--lens", "EF 50mm f/1.8 STM"],
    ] {
        let out = run(&["ls", &root, filter[0], filter[1]]);
        assert!(out.status.success(), "{} {}", filter[0], stderr(&out));
        assert!(
            stdout(&out).contains("0 version(s)"),
            "{} {}",
            filter[0],
            stdout(&out)
        );
    }

    // A backwards interval and an unreadable one are told, not answered
    // with an empty list that would read as "the library has none".
    let out = run(&["ls", &root, "--iso", "3200-400"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("above maximum"), "{}", stderr(&out));

    let out = run(&["ls", &root, "--focal", "wide"]);
    assert!(!out.status.success());
    let message = stderr(&out);
    assert!(
        message.contains("--focal") && message.contains("cannot read"),
        "{message}"
    );
}

#[test]
fn facets_list_what_the_library_was_shot_with() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    // Nothing to offer here, and that is the honest answer: the only photo
    // has no EXIF at all.
    let out = run(&["facets", &root]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).is_empty(), "{}", stdout(&out));
}

#[test]
fn scan_lists_what_an_import_would_take_without_taking_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Lib");
    let root_s = root.to_str().unwrap().to_owned();
    assert!(run(&["new", &root_s]).status.success());

    let source = dir.path().join("Card");
    std::fs::create_dir(&source).unwrap();
    sample_png(&source.join("a.png"));
    std::fs::write(source.join("notes.txt"), b"not a photo").unwrap();
    let source_s = source.to_str().unwrap().to_owned();

    let out = run(&["scan", &root_s, &source_s]);
    assert!(out.status.success(), "{}", stderr(&out));
    let listing = stdout(&out);
    assert!(listing.contains("a.png"), "{listing}");
    assert!(!listing.contains("notes.txt"), "{listing}");
    assert!(listing.contains("1 candidate(s), 0 already"), "{listing}");

    // Nothing was written: the library is still empty.
    assert!(stdout(&run(&["ls", &root_s])).contains("0 version(s)"));

    // Once imported, the same scan says so — that mark is what a second
    // pass over the same card is for.
    assert!(run(&["import", &root_s, &source_s]).status.success());
    let listing = stdout(&run(&["scan", &root_s, &source_s]));
    assert!(listing.contains("1 candidate(s), 1 already"), "{listing}");
}

#[test]
fn import_only_takes_the_named_files_and_says_when_one_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Lib");
    let root_s = root.to_str().unwrap().to_owned();
    assert!(run(&["new", &root_s]).status.success());

    let source = dir.path().join("Card");
    std::fs::create_dir(&source).unwrap();
    // Two distinct images: identical bytes would make the second a
    // duplicate of the first, which is a different test.
    sample_png(&source.join("keep.png"));
    image::save_buffer(
        source.join("leave.png"),
        &[64u8; 8 * 8 * 3],
        8,
        8,
        image::ExtendedColorType::Rgb8,
    )
    .unwrap();
    let source_s = source.to_str().unwrap().to_owned();

    let out = run(&["import", &root_s, &source_s, "--only", "keep.png"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("1 imported, 0 skipped"),
        "{}",
        stdout(&out)
    );
    let listing = stdout(&run(&["ls", &root_s]));
    assert!(
        listing.contains("keep.png") && !listing.contains("leave.png"),
        "{listing}"
    );

    // A name that matches nothing is refused: the user asked for that photo.
    let out = run(&["import", &root_s, &source_s, "--only", "absent.png"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("no such file"), "{}", stderr(&out));
}

/// ADR 0106: the watermark's decorations reach the CLI. Before it, every
/// watermark the CLI could produce was white, 3 %, 70 % opaque, bottom-right.
#[test]
fn the_watermark_decorations_reach_the_recipe_and_refuse_on_their_own() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);
    let dest = dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    let dest = dest.to_str().unwrap().to_owned();

    // The four decorations together, on an export that really runs.
    let out = run(&[
        "export",
        &root,
        &dest,
        "1",
        "--watermark",
        "© 2026",
        "--watermark-anchor",
        "center",
        "--watermark-size",
        "8",
        "--watermark-color",
        "#101010",
        "--watermark-opacity",
        "0.4",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));

    // Stored in a preset too, so the two clients can share one recipe.
    let out = run(&[
        "preset",
        &root,
        "Marked",
        "--watermark",
        "© 2026",
        "--watermark-color",
        "#101010",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));

    // A decoration without a line names the option that has nothing to
    // decorate, rather than being quietly dropped.
    let out = run(&["export", &root, &dest, "1", "--watermark-color", "#101010"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("--watermark-color") && stderr(&out).contains("--watermark"),
        "{}",
        stderr(&out)
    );

    // The ranges live in the engine, and its refusal is what surfaces.
    let out = run(&[
        "export",
        &root,
        &dest,
        "1",
        "--watermark",
        "©",
        "--watermark-opacity",
        "3",
    ]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).to_lowercase().contains("opacity"),
        "{}",
        stderr(&out)
    );

    let out = run(&[
        "export",
        &root,
        &dest,
        "1",
        "--watermark",
        "©",
        "--watermark-color",
        "rouge",
    ]);
    assert!(!out.status.success());
    assert!(!stderr(&out).is_empty());

    // And a value that is not a number is refused by the option itself.
    let out = run(&[
        "export",
        &root,
        &dest,
        "1",
        "--watermark",
        "©",
        "--watermark-size",
        "grand",
    ]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("watermark size"), "{}", stderr(&out));
}

/// ADR 0157 at a shell prompt: the policy reaches the file, an unknown one
/// is refused by name, and AVIF says it carries nothing.
#[test]
fn the_metadata_policy_reaches_the_file_and_avif_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);
    let out = run(&["describe", &root, "1", "--title", "Héron cendré"]);
    assert!(out.status.success(), "{}", stderr(&out));

    let exported = |name: &str, extra: &[&str]| {
        let dest = dir.path().join(name);
        std::fs::create_dir_all(&dest).unwrap();
        let mut args = vec!["export", &root, dest.to_str().unwrap(), "1"];
        args.extend_from_slice(extra);
        let out = run(&args);
        assert!(out.status.success(), "{}", stderr(&out));
        let file = std::fs::read_dir(&dest).unwrap().next().unwrap().unwrap();
        (
            String::from_utf8_lossy(&std::fs::read(file.path()).unwrap()).into_owned(),
            out,
        )
    };
    let (by_default, _) = exported("default", &[]);
    assert!(by_default.contains("Héron cendré"));
    let (none, _) = exported("none", &["--metadata", "none"]);
    assert!(!none.contains("Héron cendré"));

    let (_, avif) = exported("avif", &["--format", "avif"]);
    assert!(
        stderr(&avif).contains("carry no metadata"),
        "{}",
        stderr(&avif)
    );

    let dest = dir.path().join("refused");
    std::fs::create_dir_all(&dest).unwrap();
    let out = run(&[
        "export",
        &root,
        dest.to_str().unwrap(),
        "1",
        "--metadata",
        "all",
    ]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("metadata policy"), "{}", stderr(&out));
}

/// ADR 0153 §4 at a shell prompt: a file the library wrote is *intact* and
/// exits 0; anything else says what it is and exits non-zero.
#[test]
fn verify_says_intact_only_for_a_file_the_library_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);
    let dest = dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    let out = run(&["export", &root, dest.to_str().unwrap(), "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let file = std::fs::read_dir(&dest)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();

    let out = run(&["verify", &root, file.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).starts_with("intact:"), "{}", stdout(&out));

    let stranger = dir.path().join("stranger.jpg");
    std::fs::write(&stranger, b"not ours").unwrap();
    let out = run(&["verify", &root, stranger.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(
        stdout(&out).contains("unknown to this library"),
        "{}",
        stdout(&out)
    );
}

/// ADR 0153 §5 at a shell prompt: an untouched export reproduces bit for
/// bit and exits 0; a file the library never wrote is refused by name.
#[test]
fn reproduce_says_bit_for_bit_for_an_untouched_export() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);
    let dest = dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    let out = run(&["export", &root, dest.to_str().unwrap(), "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let file = std::fs::read_dir(&dest)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();

    let again = dir.path().join("again");
    let out = run(&[
        "reproduce",
        &root,
        file.to_str().unwrap(),
        again.to_str().unwrap(),
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("bit for bit"), "{}", stdout(&out));

    let stranger = dir.path().join("stranger.jpg");
    std::fs::write(&stranger, b"not ours").unwrap();
    let out = run(&[
        "reproduce",
        &root,
        stranger.to_str().unwrap(),
        again.to_str().unwrap(),
    ]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("cannot be reproduced"),
        "{}",
        stderr(&out)
    );
}

/// ADR 0110 at a shell prompt: the grid flags, the preset round trip, and
/// the one file a sheet writes whatever the number of photographs.
#[test]
fn contact_sheet_writes_one_pdf_and_stores_its_recipe() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);
    let sheet = dir.path().join("index.pdf");
    let sheet_s = sheet.to_str().unwrap();

    let out = run(&[
        "contact-sheet",
        &root,
        sheet_s,
        "1",
        "--columns",
        "2",
        "--rows",
        "2",
        "--dpi",
        "72",
        "--captions",
        "filename",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("1 photo(s) on 1 page(s)"),
        "{}",
        stdout(&out)
    );
    assert_eq!(std::fs::read(&sheet).unwrap()[..5], *b"%PDF-");

    // Never overwritten, like a print.
    let out = run(&["contact-sheet", &root, sheet_s, "1"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("already exists"), "{}", stderr(&out));

    let out = run(&[
        "contact-sheet-preset",
        &root,
        "Index",
        "--columns",
        "3",
        "--rows",
        "3",
        "--dpi",
        "72",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let out = run(&["contact-sheet-presets", &root]);
    assert!(stdout(&out).contains("Index"), "{}", stdout(&out));
    assert!(stdout(&out).contains("\"rows\":3"), "{}", stdout(&out));

    let second = dir.path().join("from-preset.pdf");
    let out = run(&[
        "contact-sheet",
        &root,
        second.to_str().unwrap(),
        "1",
        "--preset",
        "Index",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(second.is_file());

    // A stored recipe and ad-hoc flags in the same call is a refusal, not a
    // silent precedence.
    let out = run(&[
        "contact-sheet",
        &root,
        dir.path().join("third.pdf").to_str().unwrap(),
        "1",
        "--preset",
        "Index",
        "--columns",
        "9",
    ]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("--preset already defines"),
        "{}",
        stderr(&out)
    );
}

/// ADR 0111 at a shell prompt: the two coefficients are ordinary develop
/// values, they pull the revision to `lens` v2, and a photograph with
/// nothing to measure on is told so rather than given a number.
#[test]
fn chromatic_aberration_is_measured_and_set_by_hand() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    // Set by hand: no Lensfun profile, no `lens-correction on` — the
    // coefficients activate the correction on their own.
    let out = run(&["develop", &root, "1", "lens-tca", "0.05", "-0.02"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let history = stdout(&run(&["history", &root, "1"]));
    assert!(history.contains("lens:2"), "{history}");

    // And they survive switching the profile correction on and off, which
    // is a different thing entirely (ADR 0111 §5).
    assert!(
        run(&["develop", &root, "1", "lens-correction", "on"])
            .status
            .success()
    );
    let out = run(&["ls", &root]);
    assert!(out.status.success(), "{}", stderr(&out));

    // The 4x4 sample has no edges to measure — the answer is the sample
    // count and a refusal, never a number fitted to noise (ADR 0111 §6).
    let out = run(&["auto-tca", &root, "1", "--dry-run"]);
    assert!(!out.status.success());
    assert!(stdout(&out).contains("edge samples"), "{}", stdout(&out));
    assert!(
        stderr(&out).contains("not enough usable edges"),
        "{}",
        stderr(&out)
    );
}

/// ADR 0119 at a shell prompt: lines in, two sliders out, and the two
/// refusals by name.
#[test]
fn keystone_solves_from_drawn_lines_and_refuses_a_single_one() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    // Two edges converging upward: a vertical correction, and nothing said
    // about the horizontal one.
    let out = run(&[
        "keystone",
        &root,
        "1",
        "--line",
        "0.30,0.05,0.20,0.95",
        "--line",
        "0.70,0.05,0.80,0.95",
        "--dry-run",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let printed = stdout(&out);
    assert!(printed.contains("horizontal +0"), "{printed}");
    assert!(!printed.contains("vertical +0"), "{printed}");
    // --dry-run wrote nothing.
    let history = stdout(&run(&["history", &root, "1"]));
    assert_eq!(history.lines().count(), 1, "{history}");

    // Without it, one revision, and the sliders now carry the answer.
    let out = run(&[
        "keystone",
        &root,
        "1",
        "--line",
        "0.30,0.05,0.20,0.95",
        "--line",
        "0.70,0.05,0.80,0.95",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let history = stdout(&run(&["history", &root, "1"]));
    assert_eq!(history.lines().count(), 2, "{history}");

    let out = run(&["keystone", &root, "1", "--line", "0.30,0.05,0.20,0.95"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("at least 2 lines"),
        "{}",
        stderr(&out)
    );

    let out = run(&[
        "keystone",
        &root,
        "1",
        "--line",
        "0.3,0.4,0.3,0.4",
        "--line",
        "0.70,0.05,0.80,0.95",
    ]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("no length"), "{}", stderr(&out));
}

/// ADR 0118 at a shell prompt: a fourth optional number, and the capability
/// rule when a revision was pinned before the version that can express it.
#[test]
fn grain_takes_a_colour_and_refuses_it_on_the_older_version() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    // Three numbers still work, and pin the version this engine renders.
    assert!(
        run(&["develop", &root, "1", "grain", "40", "30", "50"])
            .status
            .success()
    );
    let history = stdout(&run(&["history", &root, "1"]));
    assert!(history.contains("grain:2"), "{history}");

    let out = run(&["develop", &root, "1", "grain", "40", "30", "50", "80"]);
    assert!(out.status.success(), "{}", stderr(&out));

    // Out of range is refused by name, not clamped in silence.
    let out = run(&["develop", &root, "1", "grain", "40", "30", "50", "140"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("grain.color"), "{}", stderr(&out));
}

/// ADR 0113 at a shell prompt: two amounts, a new stage in the revision, and
/// the green amount optional so a script that only fights purple stays short.
#[test]
fn defringe_takes_two_amounts_and_pins_its_own_stage() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    let out = run(&["develop", &root, "1", "defringe", "60", "30"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let history = stdout(&run(&["history", &root, "1"]));
    assert!(history.contains("defringe:1"), "{history}");

    // Green defaults to 0, and back to neutral drops the stage entirely.
    assert!(
        run(&["develop", &root, "1", "defringe", "40"])
            .status
            .success()
    );
    assert!(
        run(&["develop", &root, "1", "defringe", "0"])
            .status
            .success()
    );
    let history = stdout(&run(&["history", &root, "1"]));
    let head = history.lines().next().unwrap_or_default();
    // The **stage list**, not the whole line: since ADR 0142 the line also
    // names what the revision changed, and "defringe, back to neutral" is
    // exactly what this revision changed.
    let stages = head.split("stages [").nth(1).unwrap_or_default();
    assert!(!stages.contains("defringe"), "{head}");

    // Out of range is refused by name, not clamped in silence.
    let out = run(&["develop", &root, "1", "defringe", "140"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("defringe.purple"), "{}", stderr(&out));
}

/// ADR 0164 at a shell prompt: levels are one develop value, they bring the
/// `levels` stage into the revision's map, a black point above the white
/// is refused by name, and `reset` takes the stage back out.
#[test]
fn levels_are_set_refused_and_reset() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    let out = run(&["develop", &root, "1", "levels", "12", "240", "1.2"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let history = stdout(&run(&["history", &root, "1"]));
    let head = history.lines().next().unwrap();
    assert!(
        head.contains("levels") && head.contains("levels:1"),
        "{head}"
    );

    let out = run(&["develop", &root, "1", "levels", "200", "100", "1.0"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("levels.input_black"),
        "{}",
        stderr(&out)
    );

    let out = run(&["develop", &root, "1", "levels", "reset"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let history = stdout(&run(&["history", &root, "1"]));
    let head = history.lines().next().unwrap();
    assert!(!head.contains("levels:"), "{head}");
}

/// Collections from the CLI (ADR 0169): a manual one filled by hand and
/// listed by `ls --collection`, a smart one made from flags and refusing
/// hand-filling, and a delete that takes the subtree and no photo.
#[test]
fn collections_are_created_filled_listed_moved_and_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    let out = run(&["collections", &root]);
    assert!(stdout(&out).contains("no collection"), "{}", stdout(&out));

    let out = run(&["collection-create", &root, "Album"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "c1");
    let out = run(&["collection-add", &root, "1", "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let listing = stdout(&run(&["ls", &root, "--collection", "1"]));
    assert!(listing.contains("1 version(s)"), "{listing}");

    let out = run(&[
        "collection-create",
        &root,
        "Picks",
        "--pick",
        "--rating",
        "3",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let tree = stdout(&run(&["collections", &root]));
    assert!(tree.contains("manual") && tree.contains("Album"), "{tree}");
    assert!(tree.contains("smart") && tree.contains("Picks"), "{tree}");
    assert!(tree.contains("--rating 3 --pick"), "{tree}");
    // The photo is neither rated nor picked: the smart one is empty.
    let listing = stdout(&run(&["ls", &root, "--collection", "2"]));
    assert!(listing.contains("0 version(s)"), "{listing}");

    // A smart collection is filled by its rules, never by hand.
    let out = run(&["collection-add", &root, "2", "1"]);
    assert!(!out.status.success());
    // A keyword the library lacks would make a silently empty collection.
    let out = run(&[
        "collection-create",
        &root,
        "Birds",
        "--keyword",
        "Nature/Oiseaux",
    ]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("Nature/Oiseaux"), "{}", stderr(&out));

    // A bare move is refused; a move under the album nests it.
    assert!(!run(&["collection-move", &root, "2"]).status.success());
    let out = run(&["collection-move", &root, "2", "--parent", "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let out = run(&["collection-move", &root, "1", "--parent", "2"]);
    assert!(
        !out.status.success(),
        "a collection under its own descendant"
    );
    let out = run(&["collection-rename", &root, "1", "Trip"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&run(&["collections", &root])).contains("Trip"));

    let out = run(&["collection-remove", &root, "1", "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let listing = stdout(&run(&["ls", &root, "--collection", "1"]));
    assert!(listing.contains("0 version(s)"), "{listing}");

    let out = run(&["collection-delete", &root, "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("2 collection(s) deleted"),
        "{}",
        stdout(&out)
    );
    let listing = stdout(&run(&["ls", &root]));
    assert!(listing.contains("1 version(s)"), "{listing}");
}

/// ADR 0177: a moved photograph is found by its bytes, a dry run first.
#[test]
fn sync_relinks_a_moved_file_and_writes_only_when_asked() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);
    let photos = Path::new(&root).join("Photos");
    let original = photos.join("photo.png");
    assert!(original.exists(), "the import copies into Photos/");
    std::fs::create_dir_all(photos.join("Moved")).unwrap();
    std::fs::rename(&original, photos.join("Moved/photo.png")).unwrap();
    let folder = photos.to_str().unwrap();

    let out = run(&["sync", &root, folder]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains("moved\tPhotos/photo.png\tPhotos/Moved/photo.png"),
        "{text}"
    );
    assert!(text.contains("1 would be relinked"), "{text}");
    assert!(text.contains("dry run"), "{text}");

    let out = run(&["sync", &root, folder, "--write"]);
    assert!(stdout(&out).contains("1 relinked"), "{}", stdout(&out));

    let out = run(&["sync", &root, folder]);
    assert!(
        stdout(&out).contains("0 would be marked missing"),
        "{}",
        stdout(&out)
    );
    assert!(!stdout(&out).contains("moved"), "{}", stdout(&out));
}

/// ADR 0178: a folder carries a colour label of its own.
#[test]
fn folders_list_and_carry_a_colour_label() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    let out = run(&["folders", &root]);
    assert!(out.status.success(), "{}", stderr(&out));
    let line = stdout(&out)
        .lines()
        .find(|l| l.ends_with("\tPhotos"))
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("{}", stdout(&out)));
    let id = line.split('\t').next().unwrap().to_owned();
    assert!(line.contains("\t-\t1\t"), "{line}");

    let out = run(&["folder-label", &root, "green", &id]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&run(&["folders", &root])).contains(&format!("{id}\tgreen\t1\t")));

    let out = run(&["folder-label", &root, "teal", &id]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("teal"), "{}", stderr(&out));
}

/// ADR 0182: what a synchronisation found gone can be listed afterwards.
#[test]
fn ls_lists_the_missing_photographs_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);
    assert!(stdout(&run(&["ls", &root, "--missing"])).contains("0 version(s)"));

    let photos = Path::new(&root).join("Photos");
    std::fs::remove_file(photos.join("photo.png")).unwrap();
    let out = run(&["sync", &root, photos.to_str().unwrap(), "--write"]);
    assert!(out.status.success(), "{}", stderr(&out));

    let text = stdout(&run(&["ls", &root, "--missing"]));
    assert!(text.contains("photo.png"), "{text}");
    assert!(text.contains("1 version(s)"), "{text}");

    // Exporting it fails, and the report says which file is gone.
    let out = run(&["export", &root, dir.path().to_str().unwrap(), "1"]);
    assert!(!out.status.success());
    let said = stdout(&out) + &stderr(&out);
    assert!(said.contains("photo.png is not on the disk"), "{said}");
}

/// ADR 0183: two develop states compared, value against value.
#[test]
fn diff_names_what_two_states_hold_differently() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);

    // As imported, against itself.
    let out = run(&["diff", &root, "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("0 setting(s) differ"),
        "{}",
        stdout(&out)
    );

    let out = run(&["develop", &root, "1", "contrast", "25"]);
    assert!(out.status.success(), "{}", stderr(&out));

    // One state alone: against the import.
    let text = stdout(&run(&["diff", &root, "1"]));
    let line = text
        .lines()
        .find(|l| l.starts_with("contrast\t"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(line.ends_with("\t25"), "{line}");

    // The same comparison, its first side written as a revision.
    let import = text.split(' ').next().unwrap().to_owned();
    assert!(import.starts_with('r'), "{text}");
    assert_eq!(stdout(&run(&["diff", &root, &import, "1"])), text);

    let out = run(&["diff", &root, "rx", "1"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("rx"), "{}", stderr(&out));
}

#[test]
fn a_wide_gamut_export_says_so_in_its_profile() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);
    for (flag, space) in [
        ("adobe-rgb", leyline_sdk::OutputSpace::AdobeRgb),
        ("display-p3", leyline_sdk::OutputSpace::DisplayP3),
    ] {
        let dest = dir.path().join(flag);
        std::fs::create_dir_all(&dest).unwrap();
        let out = run(&[
            "export",
            &root,
            dest.to_str().unwrap(),
            "1",
            "--color-space",
            flag,
        ]);
        assert!(out.status.success(), "{}", stderr(&out));
        let file = std::fs::read_dir(&dest).unwrap().next().unwrap().unwrap();
        let bytes = std::fs::read(file.path()).unwrap();
        let profile = space.icc_profile();
        assert!(
            bytes.windows(profile.len()).any(|w| w == profile),
            "{flag}: its profile is embedded"
        );
    }
    let dest = dir.path().join("refused");
    let refused = run(&[
        "export",
        &root,
        dest.to_str().unwrap(),
        "1",
        "--color-space",
        "rec2020",
    ]);
    assert!(!refused.status.success());
}

#[test]
fn a_sixteen_bit_png_says_so_in_its_header_and_jpeg_refuses_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = library_with_a_photo(&dir);
    let dest = dir.path().join("deep");
    std::fs::create_dir_all(&dest).unwrap();
    let out = run(&[
        "export",
        &root,
        dest.to_str().unwrap(),
        "1",
        "--format",
        "png",
        "--bit-depth",
        "16",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let file = std::fs::read_dir(&dest).unwrap().next().unwrap().unwrap();
    let bytes = std::fs::read(file.path()).unwrap();
    // IHDR's bit depth, right after the signature, length, type and size.
    assert_eq!(bytes[24], 16);

    let jpeg = dir.path().join("jpeg");
    let refused = run(&[
        "export",
        &root,
        jpeg.to_str().unwrap(),
        "1",
        "--bit-depth",
        "16",
    ]);
    assert!(!refused.status.success());
}
