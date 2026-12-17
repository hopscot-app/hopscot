# Code signing policy

Hopscot intends to use free code signing provided by [SignPath.io](https://about.signpath.io/) with a certificate from the [SignPath Foundation](https://signpath.org/). Public Windows installers are unsigned. Signing can be enabled after the Foundation approves the project.

The signing configuration covers `Hopscot-Setup-x86_64.exe` built by the public [release workflow](../.github/workflows/release.yml). Hopscot is a Rust software KVM maintained by Revanth Roshan. It uses WebRTC.rs DTLS and adapts [Lan Mouse](https://github.com/feschber/lan-mouse) under GPL-3.0, with Beamer and ytm-rs credits documented in the [README](../README.md#attribution). Releases are published on [GitHub Releases](https://github.com/revanthlol/hopscot/releases).

The repository owner, [Revanth Roshan](https://github.com/revanthlol), is responsible for approving release signing requests. Repository maintainers review external contributions that change the code or release workflow. The signing account should require an approver for each production request and MFA for maintainers on both platforms.

When a user enables sharing, Hopscot communicates with devices on the local network to pair and share input, clipboard text, and files. Build-time signing uses SignPath and runs in GitHub Actions.

## Configure signing after approval

The repository owner applies through the [SignPath Foundation form](https://signpath.org/apply) using the Hopscot repository, Releases page, and this policy. The application should disclose the relationship to lan-mouse and request eligibility for the Hopscot installer.

1. Connect `revanthlol/hopscot` as a trusted GitHub build source in SignPath. Configure the `hopscot` project with the `release-signing` policy and import the [`windows-setup` artifact configuration](../.signpath/artifact-configurations/windows-setup.xml) with a `version` parameter.
2. In GitHub Actions settings, add `SIGNPATH_API_TOKEN` as a secret and `SIGNPATH_ORGANIZATION_ID` as a repository variable. Main and tag builds submit the installer for approval when that variable is set.
3. Approve the signing request in SignPath. The workflow checks the returned file's Authenticode signature and timestamp, then creates its SHA-256 checksum before publishing. Windows users can verify the installer from **Properties → Digital Signatures**.
