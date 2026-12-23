# Playish

Playish is a Windows desktop app that automatically records League of Legends matches. Its timeline marks match events and lets you trim and export clips. The app uses Rust, Tauri, React, TypeScript, and FFmpeg.

## Development

On Windows, install Node.js 22.12 or newer, Rust with the MSVC toolchain, the Visual Studio C++ Build Tools, and Microsoft Edge WebView2.

```powershell
npm ci
npm run tauri dev
```

Run `npm run build` to compile the frontend. Run `npm run tauri build -- --no-bundle` to build the desktop executable without creating a signed installer or updater package.

Google Drive features require your own desktop OAuth client configuration in `src-tauri/google_oauth.json`. The file is ignored by Git.

[Playish website](https://playish.co)
