use prost::Message as _;

const PROTO_ROOT: &str = "../../../proto";
const FILES: &[&str] = &[
    "lensym/v1/scenario.proto",
    "lensym/v1/engine.proto",
    "lensym/v1/event.proto",
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // protox parses the .proto files in pure Rust, so no protoc install is needed.
    let fds = protox::compile(FILES, [PROTO_ROOT])?;
    let descriptors = fds.encode_to_vec();

    // BTreeMap for every proto map: HashMap order is random per process, which would
    // make the prost encoding (and every hash over it) nondeterministic.
    tonic_prost_build::configure()
        .btree_map(".")
        .compile_fds(fds)?;
    pbjson_build::Builder::new()
        .register_descriptors(&descriptors)?
        .btree_map(["."])
        .build(&[".lensym"])?;

    // Only the schema: proto/gen and proto/dist are written by the TS build.
    println!("cargo:rerun-if-changed={PROTO_ROOT}/lensym");
    Ok(())
}
