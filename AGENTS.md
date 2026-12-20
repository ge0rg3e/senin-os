# Senin OS contribution rules

## Platform

Senin OS is a Linux distribution. Build, test, install, and run the project on Linux with the Debian-based toolchain. Windows host launchers and Windows-specific build workflows are not supported.

The QEMU preview is the supported way to test an installed system without touching the host installation. Desktop-only compositor changes should be deployed to the running test VM through the shared development workflow when possible, instead of rebuilding the guest disk.

## Commits

Use Conventional Commits with a scope that identifies the affected area. The subject is imperative, concise, and lowercase after the colon.

Examples:

```text
feat(compositor): add screenshot region selection
fix(shell): hide screenshot success notification
docs(vm): document the Linux test workflow
```

## Code and tests

Keep the desktop and core applications implemented in Rust where practical. Run the focused crate tests for a change, then run the workspace checks when the change crosses crate boundaries.
