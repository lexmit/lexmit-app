# Security Policy

## Reporting vulnerabilities

Please report security issues privately through
[GitHub Security Advisories](https://github.com/lexmit/lexmit-app/security/advisories/new).
Don't open a public issue with exploit details, tokens or private data.

Include the affected commit or version, your operating system, reproduction steps, the impact
you see, and any logs that help verify the issue.

## Supported versions

lexmit-app is an early prototype with no releases yet. Only the latest `main` receives fixes.

## Security boundaries

These are the places where the app handles input it doesn't control. Reports about them are
especially welcome.

- **Downloaded projects.** The app downloads public repositories over HTTPS and reads their
  `package.json` files and Git history. It opens a project only with the exact Lexmit version
  the project pins, and refuses a linked `lexmit.config.json`.
- **Local folders.** A folder you open with **Use my folder directly** is trusted, including
  its Git configuration. **Keep my folder as it is** works in a separate copy instead.
- **GitHub sign-in.** The app requests only session renewal and reads the public profile.
  Access and refresh tokens belong in the OS credential store. Git, project files and the
  translation sidecar must never receive them. Avatar downloads use a separate request
  without credentials.
- **The sidecar.** The app runs one sidecar executable built from npm releases of Lexmit,
  verified against the SHA-512 digests in `sidecar/engines.json`. It starts the sidecar and Git
  with a reduced environment.
- **Bundled Git.** Development builds copy the build machine's Git. The Windows test package
  bundles MinGit, checked against a pinned digest.

## Dependency alert triage

lexmit-app uses Dependabot, Dependency Review on pull requests, and a weekly `cargo audit` and
`bun audit` to track advisories. Crate versions must be at least seven days old unless an urgent
security fix needs a reviewed exception, as described in
[CONTRIBUTING.md](CONTRIBUTING.md#dependencies).

When an advisory can't be fixed yet, document the exception here: the affected dependency
chain, whether the app is actually exposed, the narrowest possible ignore, and when to remove
it. There are no advisory exceptions today.

### Unmaintained dependencies

`cargo audit` warns that these crates are unmaintained. None has a known vulnerability. All of
them come in through GPUI and its platform crates, not from the app's own crates, so moving to a
replacement depends on those upstream crates. RustSec suggests `web-time` for `instant` and
`rustls-pki-types` for `rustls-pemfile`.

`chrono`, `instant`, `paste`, `rustls-pemfile`, `ttf-parser`, `zbus_names`, `zvariant`,
`zvariant_derive`.

Review this list when GPUI is updated.

## Review record

Last reviewed: 2026-12-11. Next review: 2027-01-11, or the next GPUI update, whichever comes
first.
