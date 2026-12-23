# 正式版发布与更新签名

## 首次配置（仅维护者）

使用已安装的 Tauri CLI 在仓库外生成更新密钥。输入一个独立密码，并在安全的位置备份私钥和密码：后续版本必须使用同一密钥，才能被已安装的 FlashPad 接受。

```bash
npm run tauri -- signer generate -w "$HOME/.flashpad-signing/flashpad.key"
```

在 GitHub 仓库的 **Settings → Secrets and variables → Actions** 设置：

| 类型 | 名称 | 值 |
| --- | --- | --- |
| Repository variable | `TAURI_UPDATER_PUBLIC_KEY` | `flashpad.key.pub` 的完整内容 |
| Repository secret | `TAURI_SIGNING_PRIVATE_KEY` | `flashpad.key` 的完整内容 |
| Repository secret | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | 生成密钥时使用的密码 |

不要把私钥或密码写进仓库、聊天、普通环境文件或构建日志。公钥会嵌入正式版应用。Tauri 更新签名不替代 Apple 公证、Developer ID 或 Windows Authenticode 签名。

## 发布

- 同步更新 `package.json`、`package-lock.json`、`src-tauri/Cargo.toml`、`Cargo.lock` 和 `tauri.conf.json` 的应用版本。
- 正式版使用 `vX.Y.Z`，要求标签版本与包内应用版本相同。`vX.Y.Z-rc.N` 继续发布普通安装包，不参与稳定更新。
- 四个平台的构建先上传到一个草稿。稳定版发布前会检查完整安装包，校验每个更新包的签名与签名版本，生成 `latest.json`，然后才将发布公开并设为最新稳定版。如果某个构建失败，检查并重跑工作流；不要手动把不完整的草稿设为最新。
- 尚不具备更新功能的用户需要先手动安装一次官方稳定版。开发构建、未签名的预发布版和 Linux 系统包不会应用内安装更新。

## 发布前验收

在 Linux 可运行 `bash scripts/test-signed-update.sh`。它会在临时目录生成测试密钥并用本地更新源检查下载和验签，不安装任何软件。真实安装器验收应使用单独的测试密钥和隔离的测试发布源，安装两个连续的签名版本，在 Windows NSIS / MSI、macOS Apple Silicon / Intel 和可写目录下的 Linux AppImage 上检查升级与重启。不使用测试密钥签生产包。检查无更新、断网、取消后继续写、拒绝签名失效或版本不匹配的包，以及有草稿时阻止安装。macOS 须单独验证系统对升级后应用的启动策略。
