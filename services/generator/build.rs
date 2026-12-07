// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

fn main() {
    println!("cargo:rerun-if-changed=../../proto/quote.proto");
    let mut config = prost_build::Config::new();
    std::fs::create_dir_all("src/proto").unwrap();
    config.out_dir("src/proto");
    config.compile_protos(&["../../proto/quote.proto"], &["../../proto"]).unwrap();
}
