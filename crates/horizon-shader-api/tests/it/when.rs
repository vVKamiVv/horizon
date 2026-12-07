//! `when = "<option>"` on `[[post]]`, `[[before_world]]` and `[[resource]]` entries: which
//! entries take it, and that an option it names needs no `override`.
use horizon_shader_api::{MANIFEST, Manifest, Pack, check};

const HEAD: &str = "schema = 1\nid = \"p\"\nname = \"P\"\nversion = \"1\"\napi = \"0.2\"\n";
const POST: &str = "fn post(input: PostInput) -> vec4<f32> {\n    return input.color;\n}\n";
const OPTION: &str =
    "[[options]]\nid = \"glow\"\nname = \"Glow\"\ntype = \"bool\"\ndefault = true\n";

fn post(file: &str, keys: &str) -> String {
    format!("[[post]]\nfile = \"{file}\"\n{keys}")
}

fn refused(manifest: &str, needle: &str) {
    let e = Manifest::parse(&format!("{HEAD}{manifest}")).expect_err(manifest);
    assert!(e.contains(needle), "{needle:?} not in {e:?}");
}

#[test]
fn when_names_an_option_and_spares_the_last_passes() {
    let when = "when = \"glow\"\n";
    let d = "deferred = true\n";
    let ok = format!(
        "{}{}{}{}{OPTION}",
        post("a.wgsl", &format!("{d}{when}")),
        post("b.wgsl", d),
        post("c.wgsl", when),
        post("d.wgsl", ""),
    );
    let m = Manifest::parse(&format!("{HEAD}{ok}")).unwrap();
    assert_eq!(m.post[0].when.as_deref(), Some("glow"));
    assert_eq!(m.post[3].when, None);

    refused(
        &format!(
            "{}{}",
            post("a.wgsl", "when = \"bright\"\n"),
            post("b.wgsl", "")
        ),
        "a.wgsl: when = \"bright\" is no option",
    );
    refused(
        &format!("{}{}{OPTION}", post("a.wgsl", ""), post("b.wgsl", when)),
        "b.wgsl: the last pass of the deferred passes or of the rest draws its picture",
    );
    refused(
        &format!(
            "{}{}{OPTION}",
            post("a.wgsl", &format!("{d}{when}")),
            post("b.wgsl", "")
        ),
        "a.wgsl: the last pass of the deferred passes or of the rest draws its picture",
    );
    refused(
        &format!("[material]\nfile = \"m.wgsl\"\n{when}{OPTION}"),
        "`when` is a key of [[post]], [[before_world]] and [[resource]] only",
    );
    let resource = "[[resource]]\nname = \"glow_map\"\nformat = \"rgba16float\"\nscale = 1\n\
        keep = \"view\"\nwhen = \"bright\"\n";
    refused(
        &format!("{}{resource}", post("a.wgsl", "")),
        "glow_map: when = \"bright\" is no option",
    );
}

/// An option only `when` names switches passes; no stage needs its `override`.
#[test]
fn an_option_only_when_names_needs_no_override() {
    let manifest = format!(
        "{HEAD}{}{}{OPTION}",
        post("a.wgsl", "when = \"glow\"\n"),
        post("b.wgsl", "")
    );
    let files: std::collections::BTreeMap<String, Vec<u8>> = [
        (MANIFEST, manifest.as_str()),
        ("a.wgsl", POST),
        ("b.wgsl", POST),
    ]
    .iter()
    .map(|(n, t)| ((*n).to_owned(), t.as_bytes().to_vec()))
    .collect();
    let report = check(&Pack::from_files(files).unwrap()).unwrap();
    assert_eq!(report.stages.len(), 2);
}
