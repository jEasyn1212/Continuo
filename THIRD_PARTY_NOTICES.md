# References and third-party code

Architecture research reference: [CC Switch](https://github.com/farion1231/cc-switch), MIT License, copyright (c) 2025 Jason Young. Reviewed commit: `2db86e94da13365caae55bb08d09295e31500d21`.

Application and domain logic are independently written. The agent brand images listed below are copied from CC Switch; no upstream application source code is adapted. If subsequent changes copy or substantially adapt code, retain the upstream copyright and license, identify the affected files and originating commit here, and preserve their notices.

Agent protocol/configuration references: [Claude Code CLI](https://code.claude.com/docs/en/cli-reference), Codex CLI help, Hermes CLI parser, [MCP specification](https://modelcontextprotocol.io/specification/2025-11-25). No private profiles or configurations are included.

Dependencies are tracked in Cargo and npm manifests and lockfiles. Their licenses remain with their authors; review notices when packaging a distributable application. This project uses RustCrypto's ChaCha20-Poly1305 rather than implementing cryptographic primitives.

The MCP check client is independently written against the MCP 2025-11-25 lifecycle and stdio transport specification. No SDK or reference-server source was copied. Unix process-group cleanup uses the existing `libc` crate as a direct dependency (MIT OR Apache-2.0); upstream notices remain in the Cargo dependency distribution.

Native configuration parsing uses `toml` (MIT OR Apache-2.0); MCP merge-on-write now uses `toml_edit` 0.25.17 (MIT OR Apache-2.0) to preserve unrelated TOML settings and comments. Dependency license texts are included in development distributions. MCP adapter/installation code is independently written; CC Switch is an architecture reference only.

Skill 包重构参考上述 CC Switch 固定版本的流程，没有复制源码。新增 ZIP（zip，MIT）、YAML（serde_yaml，MIT/Apache-2.0）和 URL（url，MIT/Apache-2.0）解析依赖；只读预览使用 react-markdown 与 remark-gfm（MIT）。版本及传递依赖见锁文件，打包保留本说明。

Repository path checks use [ICU4X icu_normalizer](https://github.com/unicode-org/icu4x) 2.2.0 (Unicode-3.0) and its compiled normalization data. Retain the upstream Unicode license and copyright notice with distributions.

## Agent brand images

Local files under `apps/desktop/src/assets/agent-logos` preserve the original image bytes from CC Switch commit `2db86e94da13365caae55bb08d09295e31500d21`: `src/icons/extracted/claude.svg` → `claude-code.svg`, `openai.svg` → `codex.svg`, and `hermes.png` → `hermes.png`. Source paths and SHA-256 hashes are recorded in `source.json`.

CC Switch's MIT license and Copyright (c) 2025 Jason Young are retained in `LICENSE.cc-switch`. The SVG icon collection also credits [LobeHub Icons](https://github.com/lobehub/lobe-icons); its MIT license, Copyright (c) 2023 LobeHub, is retained in `LICENSE.lobe-icons`. Distributions include both license files and the source manifest under `licenses/agent-logos`. Brand names and marks identify third-party agent software; their respective owners retain their marks, and no endorsement is implied.

## Device keys and encrypted entries

- [age 0.11.5](https://github.com/str4d/rage/tree/7f29934dc58e058e7a588ac3a9a7e946198a73a7/age) (MIT OR Apache-2.0) supplies the age v1 X25519, scrypt and authenticated stream implementations.
- [security-framework 3.5.1](https://github.com/kornelski/rust-security-framework) (MIT OR Apache-2.0) accesses macOS Keychain.
- [tar 0.4.47](https://github.com/alexcrichton/tar-rs) (MIT OR Apache-2.0) handles uncompressed skill archives.
- [zeroize](https://github.com/RustCrypto/utils/tree/master/zeroize) (Apache-2.0 OR MIT) clears sensitive buffers.

These are linked dependencies. Retain their upstream license texts when distributing the application. Cargo.lock records the resolved versions and checksums.

## Device-owner verification (macOS)

High-risk confirmations ask macOS LocalAuthentication to verify the device owner (Touch ID or the login password), and the App shows its own confirmation dialog with AppKit's `NSAlert` (review B M3). These bindings are linked on macOS only:

- [objc2 0.6.5](https://github.com/madsmtm/objc2) (MIT) and its `objc2-encode` 4.1.0 (MIT): Objective-C runtime bindings.
- [block2 0.6.2](https://github.com/madsmtm/objc2) (MIT): Objective-C blocks, for the LocalAuthentication reply.
- [objc2-foundation 0.3.2](https://github.com/madsmtm/objc2) (MIT): `NSString` and `NSError`.
- [objc2-local-authentication 0.3.2](https://github.com/madsmtm/objc2) (Zlib OR Apache-2.0 OR MIT): `LAContext` and `deviceOwnerAuthentication`.
- [objc2-app-kit 0.3.2](https://github.com/madsmtm/objc2) (Zlib OR Apache-2.0 OR MIT), desktop App only: `NSAlert` and its text fields. It and `objc2`/`objc2-foundation` were already in Tauri's dependency tree.

No source is copied. Retain their upstream license texts when distributing the application.
