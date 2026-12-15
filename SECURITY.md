# Security policy

## Supported versions

hyve is a 0.x preview. It has not been reviewed for production use, and the code has had no security audit.

Only the latest 0.1.x release gets security fixes. A fix ships as a new release. hyve, orbic and serge pin each other exactly, so upgrade all three together.

| Version | Fixes |
|---|---|
| Latest 0.1.x release | Yes |
| Older 0.1.x releases, 0.1.0-alpha.*, 0.0.1-alpha.0 | No |

## Reporting a vulnerability

Do not open a public issue or pull request for a vulnerability.

Use GitHub's private vulnerability reporting: the Security tab of this repository, Report a vulnerability.

This covers the crates published from this repository, the `hyve` command (including how it downloads and checks prebuilt tools), and the projects `hyve init` writes. For a problem in orbic or serge, report it in that repository.

## What to include

- The affected crate or command, and its version or commit.
- The platform: OS, architecture, and the Rust version if it matters.
- Steps to reproduce, or a proof of concept.
- What an attacker can do with it, as far as you know.
- A suggested fix, if you have one.

## Bug bounty

There is no bug bounty.
