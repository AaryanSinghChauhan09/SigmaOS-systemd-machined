// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]

use systemd_machined::parse_os_release;

#[test]
fn parse_os_release_strips_quotes_and_skips_comments() {
    // Arrange
    let text = "# SigmaOS\nID=sigmaos\nPRETTY_NAME=\"SigmaOS Trixie\"\n";

    // Act
    let map = parse_os_release(text);

    // Assert
    assert_eq!(map.get("ID").map(String::as_str), Some("sigmaos"));
    assert_eq!(
        map.get("PRETTY_NAME").map(String::as_str),
        Some("SigmaOS Trixie")
    );
}
