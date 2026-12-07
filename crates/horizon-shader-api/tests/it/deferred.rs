//! `[[post]] deferred = true` (Iris's `deferred` programs): which passes may be deferred, and
//! what their prelude declares.
use horizon_shader_api::{MANIFEST, Manifest, Pack, Problem, check};

const HEAD: &str = "schema = 1\nid = \"p\"\nname = \"P\"\nversion = \"1\"\napi = \"0.2\"\n";
const POST: &str = "fn post(input: PostInput) -> vec4<f32> {\n    return input.color;\n}\n";

fn post(file: &str, keys: &str) -> String {
    format!("[[post]]\nfile = \"{file}\"\n{keys}")
}

fn refused(manifest: &str, needle: &str) {
    let e = Manifest::parse(&format!("{HEAD}{manifest}")).expect_err(manifest);
    assert!(e.contains(needle), "{needle:?} not in {e:?}");
}

fn pack(manifest: &str, files: &[(&str, &str)]) -> Pack {
    let mut all: std::collections::BTreeMap<String, Vec<u8>> = files
        .iter()
        .map(|(n, t)| ((*n).to_owned(), t.as_bytes().to_vec()))
        .collect();
    all.insert(MANIFEST.into(), format!("{HEAD}{manifest}").into_bytes());
    Pack::from_files(all).unwrap()
}

#[test]
fn deferred_passes_come_first_and_draw() {
    let d = "deferred = true\n";
    let two = format!(
        "{}{}{}",
        post("a.wgsl", d),
        post("b.wgsl", d),
        post("c.wgsl", "")
    );
    let m = Manifest::parse(&format!("{HEAD}{two}")).unwrap();
    assert_eq!(m.deferred_passes(), 2);
    let none = Manifest::parse(&format!("{HEAD}{}", post("c.wgsl", ""))).unwrap();
    assert_eq!(none.deferred_passes(), 0);
    // An `output` before the last deferred pass is a target as anywhere else.
    let out = format!("{d}output = \"ao\"\nscale = 0.5\n");
    let targets = format!(
        "{}{}{}",
        post("a.wgsl", &out),
        post("b.wgsl", d),
        post("c.wgsl", "")
    );
    Manifest::parse(&format!("{HEAD}{targets}")).unwrap();

    let late = format!(
        "{}{}{}",
        post("a.wgsl", ""),
        post("b.wgsl", d),
        post("c.wgsl", "")
    );
    refused(&late, "b.wgsl: the deferred [[post]] passes come first");
    refused(
        &post("a.wgsl", d),
        "a.wgsl: the last [[post]] pass draws the picture after the world",
    );
    let world_out = format!(
        "{}{}",
        post("a.wgsl", "deferred = true\noutput = \"ao\"\n"),
        post("c.wgsl", "")
    );
    refused(&world_out, "a.wgsl: the last deferred pass draws the world");
    let compute = "deferred = true\ncompute = true\ndispatch = [1, 1, 1]\nworkgroup = [1, 1, 1]\n\
                   writes = [\"r\"]\n";
    let computed = format!(
        "[[resource]]\nname = \"r\"\nbuffer = 4\nelement = \"u32\"\nkeep = \"view\"\n{}{}",
        post("a.wgsl", compute),
        post("c.wgsl", "")
    );
    refused(&computed, "a.wgsl: a compute pass can't be deferred");
    refused(
        "[material]\nfile = \"m.wgsl\"\ndeferred = true\n",
        "`deferred` is a key of [[post]] only",
    );
}

/// As Iris's 100 `deferred` and 100 `composite` programs: 100 deferred passes and 100 after them,
/// each counted apart.
#[test]
fn a_pack_chains_100_deferred_passes_and_100_after() {
    let chain = |deferred: usize, after: usize| {
        let d = (0..deferred).map(|i| post(&format!("d{i}.wgsl"), "deferred = true\n"));
        let a = (0..after).map(|i| post(&format!("a{i}.wgsl"), ""));
        format!("{HEAD}{}", d.chain(a).collect::<String>())
    };
    let m = Manifest::parse(&chain(100, 100)).unwrap();
    assert_eq!(m.deferred_passes(), 100);
    refused(
        &chain(101, 1)[HEAD.len()..],
        "101 deferred post passes; a pack may chain 100",
    );
}

/// Under `post_opaque`, the passes after the deferred ones read `opaque_color`; a deferred pass,
/// which runs before the copy is taken, is told to read `scene_color`.
#[test]
fn a_deferred_pass_reads_the_world_as_scene_color() {
    let reads = "fn post(input: PostInput) -> vec4<f32> {\n    \
                 return textureLoad(opaque_color, vec2<i32>(input.pixel), 0);\n}\n";
    let manifest = format!(
        "post_opaque = true\n{}{}",
        post("a.wgsl", "deferred = true\n"),
        post("c.wgsl", "")
    );
    check(&pack(&manifest, &[("a.wgsl", POST), ("c.wgsl", reads)])).unwrap();
    let p: Vec<String> = check(&pack(&manifest, &[("a.wgsl", reads), ("c.wgsl", POST)]))
        .expect_err("a deferred pass has no opaque_color")
        .iter()
        .map(Problem::to_string)
        .collect();
    assert!(
        p.iter()
            .any(|p| p.contains("`opaque_color` is taken after the deferred passes")),
        "{p:#?}"
    );
}
