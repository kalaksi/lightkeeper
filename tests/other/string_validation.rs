/*
 * SPDX-FileCopyrightText: Copyright (C) 2026 kalaksi@users.noreply.github.com
 * SPDX-License-Identifier: AGPL-3.0-or-later
 */

use lightkeeper::utils::string_validation::{
    begins_with_dash, is_package_name, is_safe_path_argument, is_safe_path_segment,
};

#[test]
fn safe_path_argument_accepts_absolute_paths_including_spaces() {
    assert!(is_safe_path_argument("/"));
    assert!(is_safe_path_argument("/tmp"));
    assert!(is_safe_path_argument("/tmp/foo"));
    assert!(is_safe_path_argument("/tmp/my file"));
    assert!(is_safe_path_argument("/var/lib/docker/volumes/data/_data"));
    assert!(is_safe_path_argument("/home/user/Compose Files/app.yml"));
}

#[test]
fn safe_path_argument_rejects_option_looking_and_relative_values() {
    assert!(!is_safe_path_argument(""));
    assert!(!is_safe_path_argument("-e"));
    assert!(!is_safe_path_argument("--rsync-path=sh"));
    assert!(!is_safe_path_argument("tmp/foo"));
    assert!(!is_safe_path_argument("./foo"));
    assert!(!is_safe_path_argument("/tmp/../etc/passwd"));
    assert!(!is_safe_path_argument("/tmp/foo/../../etc/passwd"));
}

#[test]
fn safe_path_argument_rejects_controls_and_nul() {
    assert!(!is_safe_path_argument("/tmp/\0hidden"));
    assert!(!is_safe_path_argument("\0/tmp/foo"));
    assert!(!is_safe_path_argument("/tmp/foo\0bar"));
    assert!(!is_safe_path_argument("/tmp/foo\nbar"));
    assert!(!is_safe_path_argument("/tmp/foo\rbar"));
    assert!(!is_safe_path_argument("/tmp/foo\tbar"));
}

#[test]
fn safe_path_segment_accepts_simple_names_including_spaces() {
    assert!(is_safe_path_segment("foo"));
    assert!(is_safe_path_segment("foo-bar"));
    assert!(is_safe_path_segment("my file.txt"));
    assert!(is_safe_path_segment(".bashrc"));
}

#[test]
fn safe_path_segment_rejects_separators_and_traversal() {
    assert!(!is_safe_path_segment(""));
    assert!(!is_safe_path_segment("."));
    assert!(!is_safe_path_segment(".."));
    assert!(!is_safe_path_segment("-rf"));
    assert!(!is_safe_path_segment("a/b"));
    assert!(!is_safe_path_segment(r"a\b"));
}

#[test]
fn safe_path_segment_rejects_controls_and_nul() {
    assert!(!is_safe_path_segment("a\0b"));
    assert!(!is_safe_path_segment("\0a"));
    assert!(!is_safe_path_segment("a\nb"));
    assert!(!is_safe_path_segment("a\rb"));
    assert!(!is_safe_path_segment("a\tb"));
}

#[test]
fn package_name_accepts_debian_style_names() {
    assert!(is_package_name("nginx"));
    assert!(is_package_name("curl"));
    assert!(is_package_name("g++"));
    assert!(is_package_name("libstdc++6"));
    assert!(is_package_name("python3.12-venv"));
    assert!(is_package_name("linux-image-6.1.0-21-amd64"));
    assert!(is_package_name("libglib2.0-0"));
    assert!(is_package_name("zlib1g"));
}

#[test]
fn package_name_accepts_fedora_and_rpm_style_names() {
    assert!(is_package_name("mesa-libGL"));
    assert!(is_package_name("NetworkManager"));
    assert!(is_package_name("PackageKit"));
    assert!(is_package_name("gcc-c++"));
    assert!(is_package_name("perl-Net_SSLeay"));
    assert!(is_package_name("python3-pip"));
    assert!(is_package_name("libstdc++"));
}

#[test]
fn package_name_accepts_alpine_style_names() {
    assert!(is_package_name("alpine-baselayout"));
    assert!(is_package_name("py3-pip"));
    assert!(is_package_name("font-noto"));
}

#[test]
fn package_name_rejects_option_looking_and_empty_values() {
    assert!(!is_package_name(""));
    assert!(!is_package_name("-y"));
    assert!(!is_package_name("--purge"));
    assert!(!is_package_name("+foo"));
    assert!(!is_package_name(".hidden"));
    assert!(!is_package_name("_leading"));
    assert!(!is_package_name("a b"));
    assert!(!is_package_name("a;b"));
    assert!(!is_package_name("pkg/repo"));
    assert!(!is_package_name("pkg:amd64"));
}

#[test]
fn package_name_rejects_controls_nul_and_weird_unicode() {
    assert!(!is_package_name("nginx\0"));
    assert!(!is_package_name("\0nginx"));
    assert!(!is_package_name("ngi\0nx"));
    assert!(!is_package_name("nginx\n"));
    assert!(!is_package_name("nginx;rm"));
    assert!(!is_package_name("nginx$(id)"));
    assert!(!is_package_name("nginx`id`"));
    // Cyrillic lookalike 'а' (U+0430), not ASCII 'a'
    assert!(!is_package_name("аnginx"));
    assert!(!is_package_name("nginx🚀"));
}

#[test]
fn begins_with_dash_detects_option_prefix() {
    assert!(begins_with_dash("-y"));
    assert!(begins_with_dash("--purge"));
    assert!(!begins_with_dash(""));
    assert!(!begins_with_dash("nginx"));
    assert!(!begins_with_dash("g++"));
}
