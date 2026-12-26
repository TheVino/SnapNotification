# SnapNotification

Windows volume, media and lock-key flyout. Hybrid: Tauri app with a native Rust flyout (Win32 + Direct2D, low-level keyboard hook) and a WebView2 settings window opened only on demand.

- Design (read first): `docs/superpowers/specs/2026-12-26-snapnotification-design.md`
- Code and pipeline to reuse: `F:\Desktop\Script\WeatherForecast` (same owner; Tauri v2, release workflow, settings building blocks).

## Owner rules

- The owner writes in Portuguese (pt-BR); reply in pt-BR.
- Never use emoji: UI, icons, docs, README, commits.
- Never publish machine specs (CPU model, RAM, OS build) in docs, benchmarks or releases.
- No code signing (SignPath declined). Trust comes from the portable zip, SHA256SUMS and `actions/attest`.
- Every app ships in Portuguese (pt-BR) and English with an in-app switch.
- Ask before any push, tag, release, history rewrite or system install.
- No scripted mouse or keyboard input while the owner is at the PC, unless they say they are away.
- Never copy code, name or branding from ModernFlyouts.
