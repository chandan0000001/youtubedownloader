# Instagram authentication — local configuration

ProTube tries eligible public posts/reels/carousels without credentials first. An authorized session can help when Instagram explicitly requires authentication. It does not bypass private-account permissions, age/eligibility limits or platform restrictions. Stories, Highlights and profile-picture extraction are **planned/deferred**, not implemented in v0.1.7.

## Exact terminal menu

1. Launch `protube`.
2. Enter `s` for Settings.
3. Select **Instagram Auth**.
4. Select **Import & Validate Netscape cookies.txt file**, or **Use Chrome / Brave / Firefox / Chromium browser cookies (for Instagram only)**.
5. Reopen Instagram Auth and select **Check active Instagram session status**.
6. Return to the supported media URL prompt and retry the eligible URL.
7. To clear configuration select **Remove / Clear Instagram session**. This clears the setting and the managed copy, not your browser's account or arbitrary source cookie file.

The browser application exposes Instagram Auth in its local Settings. The public ProTube product website never accepts Instagram credentials. LAN clients cannot mutate host authentication configuration.

## Browser profiles and operating systems

On Windows, Linux and compatible macOS source builds, browser access is performed by the existing local extractor using the configured browser name. The current menu does **not** offer a named-profile selector. For a specific non-default profile, export an authorized Netscape-format file locally from that profile and import the file. Do not invent `browser:profile` syntax in ProTube's normalized setting.

Browser database locks, Windows app-bound encryption, OS keychain permissions, different OS-user accounts or Linux secret-store access can prevent extraction. Close the relevant browser if safe, use the same OS account, and follow the browser/extractor's own restrictions. Never disable OS security protections to obtain cookies. If direct access remains unavailable, import a local authorized file instead.

## Managed storage

The verified implementation uses `protube_config_dir()/instagram_cookies.txt`:

- Linux default: `~/.config/protube/instagram_cookies.txt` (or XDG config directory).
- Windows default: `%APPDATA%\protube\instagram_cookies.txt`.
- macOS default: `~/Library/Application Support/protube/instagram_cookies.txt`.

`PROTUBE_CONFIG_DIR` changes the application configuration location. Native purge refuses custom overrides rather than delete arbitrary paths. The managed Unix cookie file is owner-only (`0600`); imported originals remain yours. Instagram settings are separate from YouTube/X cookie settings.

## What status checking means

Local file validation checks Netscape format, Instagram rows, an active `sessionid`, size limits and filesystem guards. **This is not live Instagram account authentication.** Browser-source status only confirms the configured source. Instagram may still reject an expired/revoked session or require a normal interactive security check on its own website.

Refresh expired sessions in your own browser, replace the local file, check configuration, then retry once. A `429` rate limit or `404` unavailable result is not an instruction to repeatedly resend credentials. ProTube's existing classifier limits automatic credential retry to recoverable authentication failures.

Never send raw cookies, session IDs, passwords, tokens or unsanitized authentication diagnostics to the developer, issue tracker, public website or unrelated services. Support through [Telegram](https://t.me/coder_chandan) should receive only sanitized version/build/OS/error information. Cookies are sensitive account credentials and necessary platform authentication requests still contact Instagram.
