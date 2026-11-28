//! Rust types and the tonic service for the `lensym.v1` protobuf package in `proto/`.
//! Every message also implements serde with ProtoJSON semantics (via pbjson).

// Generated code; its style is not ours to lint.
#[allow(clippy::all)]
pub mod v1 {
    tonic::include_proto!("lensym.v1");
    include!(concat!(env!("OUT_DIR"), "/lensym.v1.serde.rs"));
}
