//! Map distribution names to bundled OS logo identifiers.

pub fn logo_key_for_distribution(distribution: Option<&str>) -> &'static str {
    let Some(dist) = distribution.filter(|s| !s.is_empty()) else {
        return "byo";
    };
    match dist.to_ascii_lowercase().as_str() {
        "ubuntu" => "ubuntu",
        "centos" => "centos",
        "cpanel+whm" | "cpanel" => "cpanel",
        "windows" => "windows",
        "debian" => "debian",
        "fedora" => "fedora",
        "freebsd" => "freebsd",
        "opensuse" => "opensuse",
        "kde" => "kde",
        "kdeneon" => "kdeneon",
        "rocky" => "rocky",
        "almalinux" | "alma" => "alma",
        _ => "byo",
    }
}
