//! WebView account bridge. Credentials travel only through native pipes.
use super::{credential, valid_hex, Client};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    ptr,
};
use tempfile::NamedTempFile;

const RESPONSE_LIMIT: u64 = 64 * 1024;
const AVATAR_LIMIT: usize = 48 * 1024;

#[repr(C)]
struct Blob {
    size: u32,
    data: *mut u8,
}

#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(
        input: *const Blob,
        description: *const u16,
        entropy: *const Blob,
        reserved: *mut c_void,
        prompt: *mut c_void,
        flags: u32,
        output: *mut Blob,
    ) -> i32;
    fn CryptUnprotectData(
        input: *const Blob,
        description: *mut *mut u16,
        entropy: *const Blob,
        reserved: *mut c_void,
        prompt: *mut c_void,
        flags: u32,
        output: *mut Blob,
    ) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(data: *mut c_void) -> *mut c_void;
}

// DPAPI defaults to the current user. Bind the ciphertext to this service as well.
fn protect(bytes: &[u8], url: &str, encrypt: bool) -> Result<Vec<u8>> {
    const NO_UI: u32 = 1;
    let input = Blob {
        size: u32::try_from(bytes.len())?,
        data: bytes.as_ptr().cast_mut(),
    };
    let entropy = Blob {
        size: u32::try_from(url.len())?,
        data: url.as_ptr().cast_mut(),
    };
    let mut output = Blob {
        size: 0,
        data: ptr::null_mut(),
    };
    // SAFETY: both input slices remain live throughout the call. DPAPI owns the
    // returned allocation until we copy the buffer and release it with LocalFree.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                ptr::null(),
                &entropy,
                ptr::null_mut(),
                ptr::null_mut(),
                NO_UI,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                &entropy,
                ptr::null_mut(),
                ptr::null_mut(),
                NO_UI,
                &mut output,
            )
        };
        ensure!(
            ok != 0 && !output.data.is_null(),
            "无法通过 Windows 保护或读取登录状态"
        );
        let data = std::slice::from_raw_parts(output.data, output.size as usize).to_vec();
        LocalFree(output.data.cast());
        Ok(data)
    }
}

fn session_path(profile: &Path, url: &str) -> PathBuf {
    profile.join(format!(
        "{}.session",
        hex::encode(Sha256::digest(url.as_bytes()))
    ))
}

fn valid_session(token: &str) -> bool {
    token
        .strip_prefix("ws1_")
        .is_some_and(|key| valid_hex(key, 64))
}

fn load(profile: &Path, url: &str) -> Result<Option<String>> {
    let file = match File::open(session_path(profile, url)) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut buffer = Vec::new();
    file.take(16385).read_to_end(&mut buffer)?;
    ensure!(
        !buffer.is_empty() && buffer.len() <= 16384,
        "本地登录状态损坏，请重新登录"
    );
    let token = String::from_utf8(protect(&buffer, url, false)?).context("无法读取登录状态")?;
    ensure!(valid_session(&token), "本地登录状态损坏，请重新登录");
    Ok(Some(token))
}

fn update(profile: &Path, url: &str, previous: Option<&str>, next: Option<&str>) -> Result<()> {
    let path = session_path(profile, url);
    // Cover separate installations sharing one Windows user. A late 401 must
    // not erase a newer login from another request or another application.
    let guard = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("session.lock"))?;
    guard.lock()?;
    if let Some(old) = previous {
        if load(profile, url)?.as_deref() != Some(old) {
            ensure!(next.is_none(), "登录状态已发生变化，请重新登录");
            return Ok(());
        }
    }
    if let Some(token) = next {
        ensure!(valid_session(token), "登录响应无效");
        let mut file = NamedTempFile::new_in(profile)?;
        file.write_all(&protect(token.as_bytes(), url, true)?)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub(super) fn client<'a>(profile: &'a Path, url: &'a str) -> Result<Client<'a>> {
    let token = load(profile, url)?.context("登录已过期，请重新登录")?;
    Ok(Client {
        url,
        token,
        profile: Some(profile),
    })
}

pub(super) fn forget(client: &Client<'_>) -> Result<()> {
    if let Some(profile) = client.profile.filter(|_| valid_session(&client.token)) {
        update(profile, client.url, Some(&client.token), None)?;
    }
    Ok(())
}

fn check_profile_fields(profile: &Value, nickname_limit: usize) -> Result<()> {
    let name = profile["nickname"].as_str().context("昵称无效")?;
    ensure!(
        !name.trim().is_empty() && name.chars().count() <= nickname_limit,
        "昵称请使用 1 至 {nickname_limit} 个字符"
    );
    let signature = profile["signature"].as_str().context("个性签名无效")?;
    ensure!(signature.chars().count() <= 80, "个性签名最多 80 个字符");
    let avatar = profile["avatar"].as_str().context("头像无效")?;
    if !avatar.is_empty() {
        ensure!(avatar.len() <= AVATAR_LIMIT, "头像过大");
        let jpeg = avatar
            .strip_prefix("data:image/jpeg;base64,")
            .and_then(|data| STANDARD.decode(data).ok())
            .context("头像格式无效")?;
        ensure!(
            jpeg.starts_with(&[0xff, 0xd8, 0xff]) && jpeg.ends_with(&[0xff, 0xd9]),
            "头像格式无效"
        );
    }
    Ok(())
}

fn profile_reply(body: &Value, reply: &Value) -> Result<Value> {
    let profile = &reply["profile"];
    let id = profile["authorId"].as_str().context("作者编号无效")?;
    let own = profile["own"].as_bool().context("作者资料无效")?;
    ensure!(valid_hex(id, 32), "作者编号无效");
    // Both saving and an empty authorId refer to the signed-in user's profile.
    match body["authorId"].as_str() {
        Some(expected) if !expected.is_empty() => ensure!(id == expected, "作者资料不匹配"),
        _ => ensure!(own, "个人资料不匹配"),
    }
    check_profile_fields(profile, 64)?;
    let mut public = json!({});
    for key in ["authorId", "nickname", "signature", "avatar", "own"] {
        public[key] = profile[key].clone();
    }
    for key in ["works", "hearts", "downloads"] {
        public[key] = json!(profile[key].as_u64().context("作者统计无效")?);
    }
    if ["following", "followers", "isFollowing", "canFollow"]
        .iter()
        .any(|k| profile.get(k).is_some())
    {
        for key in ["following", "followers"] {
            public[key] = json!(profile[key].as_u64().context("关注统计无效")?);
        }
        for key in ["isFollowing", "canFollow"] {
            public[key] = json!(profile[key].as_bool().context("关注状态无效")?);
        }
    }
    if let Some(state) = body["state"].as_str() {
        ensure!(
            !own && public["isFollowing"].as_bool() == Some(state == "1"),
            "关注操作未生效，请刷新主页"
        );
    }
    Ok(json!({"profile":public}))
}

fn relations_reply(body: &Value, reply: &Value) -> Result<Value> {
    let page = reply["page"].as_u64().context("关注列表页码无效")?;
    let total = reply["total"].as_u64().context("关注列表统计无效")?;
    let items = reply["items"].as_array().context("关注列表无效")?;
    ensure!(
        page.to_string() == body["page"].as_str().unwrap_or_default()
            && reply["pageSize"] == 12
            && items.len() <= 12,
        "关注列表页码无效"
    );
    let mut public = Vec::new();
    for entry in items {
        let id = entry["authorId"].as_str().context("作者编号无效")?;
        ensure!(
            valid_hex(id, 32) && entry["isFollowing"].is_boolean(),
            "关注关系无效"
        );
        check_profile_fields(entry, 64)?;
        public.push(
            json!({"authorId":id, "nickname":entry["nickname"], "avatar":entry["avatar"],
                           "signature":entry["signature"], "isFollowing":entry["isFollowing"]}),
        );
    }
    Ok(json!({"items":public, "page":page, "pageSize":12, "total":total}))
}

fn payload(op: &str, params: &Value, device: &str) -> Result<Value> {
    let fields: &[&str] = match op {
        "captcha" => &[],
        "sendCode" | "sendResetCode" => &["email", "captchaId", "captchaCode"],
        "checkResetCode" => &["email", "emailCode"],
        "resetPassword" => &["email", "emailCode", "newPassword"],
        "register" => &["username", "password", "nickname", "email", "emailCode"],
        "login" => &["username", "password"],
        "password" => &["password", "newPassword"],
        "deleteAccount" => &["password"],
        "nickname" => &["nickname"],
        "profile" => &["authorId"],
        "follow" => &["authorId", "state"],
        "presence" => &["state"],
        "relations" => &["kind", "page"],
        "saveProfile" => &["nickname", "signature", "avatar"],
        "status" | "claim" => return Ok(json!({"device":device})),
        "logout" => &[],
        _ => bail!("无效的账号操作"),
    };
    let mut body = json!({});
    for &field in fields {
        body[field] = Value::String(params[field].as_str().context("账号资料不完整")?.to_owned());
    }
    if op == "deleteAccount" {
        ensure!(
            params.as_object().is_some_and(|request| request.len() == 3)
                && params["confirm"].as_bool() == Some(true)
                && params["password"].as_str().is_some_and(|p| !p.is_empty()),
            "请填写密码并明确确认注销"
        );
        body["confirm"] = json!(true);
    }
    if op == "register"
        && (params.get("privacyVersion").is_some() || params.get("overseasConsent").is_some())
    {
        ensure!(
            params["privacyVersion"] == "1.3.1"
                && params["overseasConsent"].as_bool() == Some(true),
            "请确认当前隐私政策与境外处理授权"
        );
        body["privacyVersion"] = json!("1.3.1");
        body["overseasConsent"] = json!(true);
    }
    let limit = if op == "saveProfile" { 64 * 1024 } else { 4096 };
    ensure!(serde_json::to_vec(&body)?.len() <= limit, "账号资料过长");
    if op == "profile" {
        let id = body["authorId"].as_str().context("作者编号无效")?;
        ensure!(id.is_empty() || valid_hex(id, 32), "作者编号无效");
    } else if op == "follow" {
        ensure!(
            valid_hex(body["authorId"].as_str().unwrap_or_default(), 32)
                && matches!(body["state"].as_str(), Some("0" | "1")),
            "关注请求无效"
        );
    } else if op == "presence" {
        ensure!(
            matches!(body["state"].as_str(), Some("0" | "1")),
            "在线状态无效"
        );
    } else if op == "relations" {
        let page = body["page"].as_str().unwrap_or_default();
        ensure!(
            matches!(body["kind"].as_str(), Some("following" | "followers"))
                && (1..=7).contains(&page.len())
                && !page.starts_with('0')
                && page.bytes().all(|b| b.is_ascii_digit()),
            "关注列表或页码无效"
        );
    } else if op == "saveProfile" {
        check_profile_fields(&body, 20)?;
    }
    Ok(body)
}

fn verification_reply(op: &str, reply: &Value) -> Result<Value> {
    match op {
        "captcha" => {
            let id = reply["captchaId"].as_str().context("图形验证码响应无效")?;
            let image = reply["captchaImage"]
                .as_str()
                .context("图形验证码响应无效")?;
            ensure!(
                valid_hex(id, 32) && image.len() <= 60 * 1024,
                "图形验证码响应无效"
            );
            let png = image
                .strip_prefix("data:image/png;base64,")
                .and_then(|data| STANDARD.decode(data).ok())
                .context("图形验证码格式无效")?;
            ensure!(png.starts_with(b"\x89PNG\r\n\x1a\n"), "图形验证码格式无效");
            Ok(json!({"captchaId":id, "captchaImage":image}))
        }
        "sendCode" | "sendResetCode" => {
            let retry = reply["retryAfter"]
                .as_u64()
                .filter(|n| (1..=3600).contains(n))
                .context("邮箱验证码响应无效")?;
            ensure!(reply["sent"] == true, "验证码未发送，请稍后重试");
            Ok(json!({"sent":true, "retryAfter":retry}))
        }
        "checkResetCode" => {
            ensure!(reply["verified"] == true, "邮箱验证码无效或已过期");
            Ok(json!({"verified":true}))
        }
        _ => bail!("无效的验证码操作"),
    }
}

fn post(client: &Client<'_>, op: &str, body: &Value) -> Result<(u16, Value)> {
    #[cfg(workshop_local)]
    if client.url == super::endpoint()? {
        super::local::ensure_running()?;
    }
    let limit = if op == "relations" {
        1 << 20
    } else {
        RESPONSE_LIMIT
    };
    let (mut cmd, _ca) = client.curl("POST", limit, if op == "logout" { "8" } else { "30" })?;
    let mut child = cmd
        .args([
            "--header",
            "Content-Type: application/json",
            "--write-out",
            "%{stderr}%{http_code}",
            "--output",
            "-",
        ])
        .arg(format!("{}/v1/mods/account/{op}", client.url))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("无法启动 Windows 网络组件 curl.exe")?;
    let mut response = Vec::new();
    let transfer = (|| -> Result<()> {
        {
            let mut input = child.stdin.take().context("网络组件不可用")?;
            client.write_headers(&mut input)?;
            // Quote the entire JSON string a second time for curl's config parser.
            // No WebView input is ever interpreted as a new line or option.
            writeln!(
                input,
                "data-raw = {}",
                serde_json::to_string(&body.to_string())?
            )?;
        }
        child
            .stdout
            .take()
            .context("网络组件不可用")?
            .take(limit + 1)
            .read_to_end(&mut response)?;
        ensure!(response.len() as u64 <= limit, "账号响应过大");
        Ok(())
    })();
    if let Err(e) = transfer {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    let result = child.wait_with_output()?;
    ensure!(
        result.status.success(),
        "无法连接卡牌创意工坊，请检查网络后重试"
    );
    let status = std::str::from_utf8(&result.stderr)?.parse::<u16>()?;
    let value: Value = serde_json::from_slice(&response).context("账号响应无效")?;
    ensure!(value.is_object(), "账号响应无效");
    Ok((status, value))
}

pub(super) fn request(profile: &Path, url: &str, params: &Value) -> Result<Value> {
    let op = params["op"].as_str().context("缺少账号操作")?;
    let device = credential(profile, url)?;
    let body = payload(op, params, &device)?;
    let authenticating = matches!(op, "login" | "register" | "resetPassword");
    let verifying = matches!(
        op,
        "captcha" | "sendCode" | "sendResetCode" | "checkResetCode"
    );
    let token = if authenticating || verifying {
        device
    } else {
        match load(profile, url)? {
            Some(session) => session,
            None if matches!(op, "status" | "logout") => return Ok(json!({"account":null})),
            None => bail!("请先登录"),
        }
    };
    let client = Client {
        url,
        token,
        profile: Some(profile),
    };
    if op == "status" && params["firstPage"].is_object() {
        // Use the saved session only, and keep the normal status call for account settings.
        #[cfg(workshop_local)]
        if client.url == super::endpoint()? {
            super::local::ensure_running()?;
        }
        let dir = tempfile::tempdir()?;
        let page = client.list(&params["firstPage"], dir.path(), &dir.path().join("reply"))?;
        ensure!(
            page["account"]["username"].is_string() && page["account"]["nickname"].is_string(),
            "账号响应无效"
        );
        return Ok(json!({"account":page["account"],"firstPage":page}));
    }
    if op == "logout" {
        forget(&client)?;
    }
    let (status, value) = match post(&client, op, &body) {
        Err(_) if op == "logout" => return Ok(json!({"account":null})),
        result => result?,
    };
    if op == "logout" {
        return Ok(json!({"account":null}));
    }
    client.check_status(status, &value)?;
    if op == "deleteAccount" {
        ensure!(value["deleted"].as_bool() == Some(true), "账号注销响应无效");
        forget(&client)?;
        return Ok(json!({"account":null, "deleted":true}));
    }
    if verifying {
        return verification_reply(op, &value);
    }
    if op == "presence" {
        ensure!(value["ok"].as_bool() == Some(true), "在线状态响应无效");
        return Ok(json!({"ok":true}));
    }
    if op == "relations" {
        return relations_reply(&body, &value);
    }
    if matches!(op, "profile" | "saveProfile" | "follow") {
        return profile_reply(&body, &value);
    }
    let mut result = json!({"account":null});
    if op == "status" && value.get("account").is_some_and(Value::is_null) {
        forget(&client)?;
        return Ok(result);
    } else {
        let account = &value["account"];
        let username = account["username"].as_str().context("账号响应无效")?;
        let nickname = account["nickname"].as_str().context("账号响应无效")?;
        result["account"] = json!({"username":username, "nickname":nickname});
    }
    if matches!(op, "status" | "claim") {
        for key in ["deviceWorks", "deviceHearts"] {
            result[key] = json!(value[key].as_u64().context("账号统计响应无效")?);
        }
    }
    if authenticating || op == "password" {
        let session = value["session"].as_str().context("登录响应无效")?;
        let old = (op == "password").then_some(client.token.as_str());
        update(profile, url, old, Some(session))?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirm_deletion_and_registration_consent_are_typed() -> Result<()> {
        let device = "a".repeat(64);
        let mut deletion = json!({"op":"deleteAccount","password":"password"});
        assert!(payload("deleteAccount", &deletion, &device).is_err());
        for bad in [json!(false), json!("true"), json!(1), Value::Null] {
            deletion["confirm"] = bad;
            assert!(payload("deleteAccount", &deletion, &device).is_err());
        }
        deletion["confirm"] = json!(true);
        assert_eq!(
            payload("deleteAccount", &deletion, &device)?,
            json!({"password":"password","confirm":true})
        );
        for bad in [json!(""), json!(1), Value::Null] {
            deletion["password"] = bad;
            assert!(payload("deleteAccount", &deletion, &device).is_err());
        }
        deletion["password"] = json!("password");
        deletion["authorId"] = json!("not allowed");
        assert!(payload("deleteAccount", &deletion, &device).is_err());

        let mut registration = json!({
            "username":"winter","password":"password","nickname":"星雪",
            "email":"winter@example.invalid","emailCode":"012345"
        });
        let mut expected = registration.clone();
        registration["op"] = json!("register");
        registration["privacyVersion"] = json!("1.3.1");
        assert!(payload("register", &registration, &device).is_err());
        for bad in [json!(false), json!("true"), json!(1), Value::Null] {
            registration["overseasConsent"] = bad;
            assert!(payload("register", &registration, &device).is_err());
        }
        registration["overseasConsent"] = json!(true);
        expected["privacyVersion"] = json!("1.3.1");
        expected["overseasConsent"] = json!(true);
        assert_eq!(payload("register", &registration, &device)?, expected);
        registration["privacyVersion"] = json!("unknown");
        assert!(payload("register", &registration, &device).is_err());
        registration
            .as_object_mut()
            .unwrap()
            .remove("privacyVersion");
        assert!(payload("register", &registration, &device).is_err());
        Ok(())
    }

    #[test]
    fn account_payload_uses_native_device_and_whitelists_operations() -> Result<()> {
        let device = "d".repeat(64);
        let js = json!({
            "device": "forged", "op":"nickname", "url":"https://other.invalid", "session":"none",
            "username":"tester", "nickname":"作者", "password":"test", "newPassword":"changed",
            "recoveryCode":"ABC", "email":"tester@example.invalid", "emailCode":"000004",
            "captchaId":"1234567890abcdef1234567890abcdef", "captchaCode":"M7QR"
        });
        for op in ["claim", "status"] {
            assert_eq!(payload(op, &js, &device)?, json!({"device":device}));
        }
        assert_eq!(
            payload("login", &js, &device)?,
            json!({"username":"tester","password":"test"})
        );
        assert_eq!(
            payload("password", &js, &device)?,
            json!({"password":"test","newPassword":"changed"})
        );
        assert_eq!(
            payload("nickname", &js, &device)?,
            json!({"nickname":"作者"})
        );
        assert!(payload("recover", &js, &device).is_err());
        assert_eq!(payload("logout", &js, &device)?, json!({}));
        assert_eq!(payload("captcha", &js, &device)?, json!({}));
        for op in ["sendCode", "sendResetCode"] {
            assert_eq!(
                payload(op, &js, &device)?,
                json!({
                    "email":"tester@example.invalid", "captchaId":"1234567890abcdef1234567890abcdef", "captchaCode":"M7QR"
                })
            );
        }
        assert_eq!(
            payload("checkResetCode", &js, &device)?,
            json!({
                "email":"tester@example.invalid","emailCode":"000004"
            })
        );
        assert_eq!(
            payload("resetPassword", &js, &device)?,
            json!({
                "email":"tester@example.invalid","emailCode":"000004","newPassword":"changed"
            })
        );
        assert_eq!(
            payload("register", &js, &device)?,
            json!({
                "username":"tester", "nickname":"作者", "password":"test", "email":"tester@example.invalid", "emailCode":"000004"
            })
        );
        assert!(payload(
            "register",
            &json!({"username":"tester","password":"test","nickname":"作者"}),
            &device
        )
        .is_err());
        assert!(payload("status?user=other", &js, &device).is_err());
        assert!(payload(
            "register",
            &json!({"username":"tester","password":true}),
            &device
        )
        .is_err());
        Ok(())
    }

    #[test]
    fn verification_only_returns_validated_public_fields() -> Result<()> {
        let id = "a".repeat(32);
        let image = "data:image/png;base64,iVBORw0KGgo=";
        let reply =
            json!({"captchaId":id, "captchaImage":image, "answer":"hidden", "session":"hidden"});
        assert_eq!(
            verification_reply("captcha", &reply)?,
            json!({"captchaId":id,"captchaImage":image})
        );
        for bad in [
            "https://example.invalid",
            "data:image/png;base64,YWJj",
            "data:image/png;base64,invalid",
        ] {
            assert!(
                verification_reply("captcha", &json!({"captchaId":id,"captchaImage":bad})).is_err()
            );
        }
        assert!(
            verification_reply("captcha", &json!({"captchaId":"bad","captchaImage":image}))
                .is_err()
        );
        for bad in [
            json!({"sent":false,"retryAfter":60}),
            json!({"sent":true,"retryAfter":0}),
            json!({"sent":true,"retryAfter":3601}),
            json!({"sent":true,"retryAfter":"60"}),
        ] {
            for op in ["sendCode", "sendResetCode"] {
                assert!(verification_reply(op, &bad).is_err());
            }
        }
        for bad in [
            json!({}),
            json!({"verified":false}),
            json!({"verified":"true"}),
        ] {
            assert!(verification_reply("checkResetCode", &bad).is_err());
        }
        assert_eq!(
            verification_reply(
                "checkResetCode",
                &json!({"verified":true,"session":"hidden"})
            )?,
            json!({"verified":true})
        );
        Ok(())
    }

    fn large_avatar() -> String {
        // Exercise the pipe close to the 48 KiB data URL limit.
        let mut bytes = vec![0xff, 0xd8, 0xff];
        bytes.resize(36_844, 0);
        bytes.extend([0xff, 0xd9]);
        format!("data:image/jpeg;base64,{}", STANDARD.encode(bytes))
    }

    #[test]
    fn follow_and_relation_payloads_are_bounded_and_private() -> Result<()> {
        let id = "a".repeat(32);
        let member = json!({"authorId":id,"nickname":"作者","avatar":"","signature":"",
                           "isFollowing":true,"username":"private"});
        let body = payload(
            "relations",
            &json!({"kind":"followers","page":"2","authorId":id}),
            "",
        )?;
        assert!(body.get("authorId").is_none());
        let reply = json!({"items":[member],"page":2,"pageSize":12,"total":13});
        assert!(relations_reply(&body, &reply)?["items"][0]
            .get("username")
            .is_none());
        for p in ["", "0", "01", "1.5", "10000000", "-1"] {
            assert!(payload("relations", &json!({"kind":"following","page":p}), "").is_err());
        }
        let follow = payload("follow", &json!({"authorId":id,"state":"1"}), "")?;
        assert!(payload("follow", &json!({"authorId":id,"state":true}), "").is_err());
        let mut info = member.clone();
        for k in ["works", "hearts", "downloads", "following", "followers"] {
            info[k] = json!(0);
        }
        info["own"] = json!(false);
        info["canFollow"] = json!(true);
        assert_eq!(
            profile_reply(&follow, &json!({"profile":info}))?["profile"]["isFollowing"],
            true
        );
        info["isFollowing"] = json!(false);
        assert!(profile_reply(&follow, &json!({"profile":info})).is_err());
        Ok(())
    }

    #[test]
    fn profile_requires_login_and_only_accepts_public_fields() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let device = "d".repeat(64);
        let id = "a".repeat(32);
        let avatar = large_avatar();
        let own = json!({"op":"profile","authorId":""});
        let other = json!({"authorId":id});
        let save = json!({
            "op":"saveProfile","nickname":"雪".repeat(20),"signature":"★".repeat(80),
            "avatar":avatar,"authorId":id,"email":"private@example.invalid"
        });
        for input in [&own, &save] {
            let err = request(folder.path(), "https://example.invalid", input).unwrap_err();
            assert_eq!(err.to_string(), "请先登录");
        }
        assert_eq!(payload("profile", &own, &device)?, json!({"authorId":""}));
        assert_eq!(payload("profile", &other, &device)?, other);
        assert_eq!(
            payload("saveProfile", &save, &device)?,
            json!({"nickname":save["nickname"],"signature":save["signature"],"avatar":avatar})
        );
        for invalid in [
            json!({}),
            json!({"authorId":"F".repeat(32)}),
            json!({"authorId":"../"}),
        ] {
            assert!(payload("profile", &invalid, &device).is_err());
        }
        let mut cleared = save.clone();
        cleared["signature"] = json!("");
        cleared["avatar"] = json!("");
        assert!(payload("saveProfile", &cleared, &device).is_ok());
        for (key, value) in [
            ("nickname", json!(" ")),
            ("nickname", json!("名".repeat(21))),
            ("signature", json!("字".repeat(81))),
            ("avatar", json!(format!("{avatar}AAAA"))),
            ("avatar", json!("https://example.invalid")),
            ("avatar", json!("data:image/jpeg;base64,YWJj")),
        ] {
            let mut bad = save.clone();
            bad[key] = value;
            assert!(payload("saveProfile", &bad, &device).is_err());
        }
        assert!(payload("nickname", &json!({"nickname":"X".repeat(4096)}), &device).is_err());
        let mut reply = json!({"profile":{
            "authorId":id, "nickname":"客".repeat(64), "signature":"", "avatar":"",
            "works":5,"hearts":0,"downloads":8,"own":false
        }});
        let expected = reply.clone();
        reply["profile"]["email"] = json!("private@example.invalid");
        reply["session"] = json!("private");
        assert_eq!(profile_reply(&other, &reply)?, expected);
        assert!(profile_reply(&own, &reply).is_err());
        for (key, value) in [
            ("authorId", json!("b".repeat(32))),
            ("own", json!(1)),
            ("hearts", json!(-1)),
            ("downloads", json!(2.5)),
            ("works", json!("0")),
            ("avatar", json!("file:///tmp/avatar.jpg")),
        ] {
            let mut bad = reply.clone();
            bad["profile"][key] = value;
            assert!(profile_reply(&other, &bad).is_err());
        }
        Ok(())
    }

    #[test]
    fn session_is_user_protected_service_bound_and_late_expiry_safe() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = dir.path();
        let first = "https://one.invalid";
        let other = "https://two.invalid";
        let old = format!("ws1_{}", "a".repeat(64));
        let new = format!("ws1_{}", "b".repeat(64));
        let device = credential(profile, first)?;
        assert!(update(profile, first, None, Some("ws1_invalid")).is_err());
        update(profile, first, None, Some(&old))?;
        let bytes = fs::read(session_path(profile, first))?;
        assert!(!bytes.windows(old.len()).any(|v| v == old.as_bytes()));
        assert!(protect(&bytes, other, false).is_err());
        assert!(load(profile, other)?.is_none());
        let stale = client(profile, first)?;
        assert_eq!(stale.token, old);
        update(profile, first, Some(&old), Some(&new))?;
        let expired = json!({"code":"session_expired"});
        assert_eq!(
            stale.check_status(401, &expired).unwrap_err().to_string(),
            "登录已过期，请重新登录"
        );
        let current = client(profile, first)?;
        assert_eq!(current.token, new);
        assert!(current
            .check_status(401, &json!({"error":"接入错误"}))
            .is_err());
        assert!(current.check_status(503, &expired).is_err());
        assert_eq!(client(profile, first)?.token, new);
        assert!(current.check_status(401, &expired).is_err());
        assert!(client(profile, first).is_err());
        assert_eq!(credential(profile, first)?, device);
        assert_eq!(
            request(profile, first, &json!({"op":"status"}))?,
            json!({"account":null})
        );
        Ok(())
    }

    #[cfg(not(workshop_cloud_test))]
    #[test]
    fn account_deletion_requires_session_and_verified_success() -> Result<()> {
        use std::time::Duration;
        let folder = tempfile::tempdir()?;
        let dir = folder.path();
        let server =
            tiny_http::Server::http(("127.0.0.1", 0)).map_err(|e| anyhow::anyhow!("{e}"))?;
        let url = format!("http://{}", server.server_addr());
        let params = json!({"op":"deleteAccount","password":"old password","confirm":true});
        assert!(request(dir, &url, &params).is_err());
        let token = format!("ws1_{}", "e".repeat(64));
        let other = "https://another.example.invalid";
        update(dir, &url, None, Some(&token))?;
        update(dir, other, None, Some(&token))?;
        let auth = format!("Bearer {token}");
        let listener = std::thread::spawn(move || {
            for (code, reply) in [
                (401, json!({"error":"密码错误"})),
                (200, json!({"account":null,"deleted":"true"})),
                (200, json!({"account":null,"deleted":true,"private":"omit"})),
            ] {
                let mut incoming = server
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap()
                    .unwrap();
                assert_eq!(incoming.url(), "/v1/mods/account/deleteAccount");
                assert_eq!(incoming.method(), &tiny_http::Method::Post);
                assert!(incoming
                    .headers()
                    .iter()
                    .any(|h| { h.field.equiv("Authorization") && h.value.as_str() == auth }));
                let body: Value = serde_json::from_reader(incoming.as_reader()).unwrap();
                assert_eq!(body, json!({"password":"old password","confirm":true}));
                incoming
                    .respond(
                        tiny_http::Response::from_string(reply.to_string()).with_status_code(code),
                    )
                    .unwrap();
            }
        });
        for _ in 0..2 {
            assert!(request(dir, &url, &params).is_err());
            assert_eq!(load(dir, &url)?.as_ref(), Some(&token));
        }
        assert_eq!(
            request(dir, &url, &params)?,
            json!({"account":null,"deleted":true})
        );
        assert!(load(dir, &url)?.is_none());
        assert_eq!(load(dir, other)?, Some(token));
        listener.join().unwrap();
        Ok(())
    }

    #[cfg(not(workshop_cloud_test))]
    #[test]
    fn account_pipe_preserves_special_characters_rotates_and_never_retries() -> Result<()> {
        use std::time::Duration;
        let folder = tempfile::tempdir()?;
        let dir = folder.path();
        let server =
            tiny_http::Server::http(("127.0.0.1", 0)).map_err(|e| anyhow::anyhow!("{e}"))?;
        let url = format!("http://{}", server.server_addr());
        let device = credential(dir, &url)?;
        let secret = "冬日\\密码\" ?% +\\";
        let saved =
            json!({"nickname":"星雪","signature":"星光 + & \"冬日\"","avatar":large_avatar()});
        let saved_fields = saved.clone();
        let listener = std::thread::spawn(move || {
            let mut token = device.clone();
            for operation in [
                "captcha",
                "sendCode",
                "register",
                "status",
                "claim",
                "password",
                "logout",
                "login",
                "saveProfile",
                "profile",
                "heart",
                "sendResetCode",
                "checkResetCode",
                "resetPassword",
                "logout",
            ] {
                let mut incoming = server
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap()
                    .unwrap();
                let suffix = if operation == "heart" {
                    format!("{}/heart", "0".repeat(32))
                } else {
                    format!("account/{operation}")
                };
                assert_eq!(incoming.url(), format!("/v1/mods/{suffix}"));
                assert_eq!(incoming.method(), &tiny_http::Method::Post);
                let auth = format!("Bearer {token}");
                assert!(incoming
                    .headers()
                    .iter()
                    .any(|h| h.field.equiv("Authorization") && h.value.as_str() == auth));
                let body: Value = serde_json::from_reader(incoming.as_reader()).unwrap();
                let expected = match operation {
                    "sendCode" | "sendResetCode" => {
                        json!({"email":"winter+work@example.invalid","captchaId":"a".repeat(32),"captchaCode":"QR51"})
                    }
                    "checkResetCode" => {
                        json!({"email":"winter+work@example.invalid","emailCode":"098765"})
                    }
                    "resetPassword" => {
                        json!({"email":"winter+work@example.invalid","emailCode":"098765","newPassword":secret})
                    }
                    "register" => {
                        json!({"username":"winter","password":secret,"nickname":"星雪","email":"winter+work@example.invalid","emailCode":"012345"})
                    }
                    "login" => {
                        json!({"username":"winter+work@example.invalid","password":"changed"})
                    }
                    "saveProfile" => saved_fields.clone(),
                    "profile" => json!({"authorId":""}),
                    "status" | "claim" => json!({"device":device}),
                    "password" => json!({"password":secret,"newPassword":"changed"}),
                    "heart" => json!({"hearted":true}),
                    _ => json!({}),
                };
                assert_eq!(body, expected);
                let mut reply =
                    json!({"account":{"username":"winter","nickname":"星雪","private":"omit"}});
                match operation {
                    "captcha" => {
                        reply = json!({"captchaId":"a".repeat(32),"captchaImage":"data:image/png;base64,iVBORw0KGgo=","answer":"omit"})
                    }
                    "sendCode" | "sendResetCode" => {
                        reply = json!({"sent":true,"retryAfter":60,"code":"omit","session":"omit"})
                    }
                    "checkResetCode" => reply = json!({"verified":true,"session":"omit"}),
                    "profile" | "saveProfile" => {
                        reply = json!({"profile":{
                            "authorId":"b".repeat(32),"nickname":"星雪","signature":saved_fields["signature"],
                            "avatar":saved_fields["avatar"],"works":4,"hearts":5,"downloads":6,
                            "own":true,"email":"private@example.invalid"
                        }})
                    }
                    "register" | "password" | "login" | "resetPassword" => {
                        token = format!(
                            "ws1_{}",
                            match operation {
                                "register" => "a",
                                "password" => "b",
                                "resetPassword" => "f",
                                _ => "c",
                            }
                            .repeat(64)
                        );
                        reply["session"] = json!(token);
                    }
                    "status" | "claim" => {
                        reply["deviceWorks"] = json!(if operation == "status" { 4 } else { 0 });
                        reply["deviceHearts"] = json!(0);
                    }
                    "logout" => {
                        token = device.clone();
                        reply = json!({"account":null});
                    }
                    "heart" => {
                        token = device.clone();
                        reply = json!({"code":"session_expired"});
                    }
                    _ => unreachable!(),
                }
                let code = if operation == "heart" { 401 } else { 200 };
                incoming
                    .respond(
                        tiny_http::Response::from_string(reply.to_string()).with_status_code(code),
                    )
                    .unwrap();
            }
            assert!(server
                .recv_timeout(Duration::from_millis(250))
                .unwrap()
                .is_none());
        });
        let captcha = request(dir, &url, &json!({"op":"captcha"}))?;
        assert_eq!(
            captcha,
            json!({"captchaId":"a".repeat(32),"captchaImage":"data:image/png;base64,iVBORw0KGgo="})
        );
        let sent = request(
            dir,
            &url,
            &json!({"op":"sendCode","email":"winter+work@example.invalid","captchaId":captcha["captchaId"],"captchaCode":"QR51"}),
        )?;
        assert_eq!(sent, json!({"sent":true,"retryAfter":60}));
        assert!(load(dir, &url)?.is_none());
        let registered = request(
            dir,
            &url,
            &json!({"op":"register","username":"winter","password":secret,"nickname":"星雪","email":"winter+work@example.invalid","emailCode":"012345"}),
        )?;
        assert_eq!(
            registered,
            json!({"account":{"username":"winter","nickname":"星雪"}})
        );
        assert_eq!(
            request(dir, &url, &json!({"op":"status","device":"forged"}))?["deviceWorks"],
            4
        );
        assert_eq!(
            request(dir, &url, &json!({"op":"claim"}))?["deviceWorks"],
            0
        );
        let updated = request(
            dir,
            &url,
            &json!({"op":"password","password":secret,"newPassword":"changed"}),
        )?;
        assert!(updated.get("session").is_none());
        assert_eq!(
            request(dir, &url, &json!({"op":"logout"}))?,
            json!({"account":null})
        );
        assert!(load(dir, &url)?.is_none());
        let logged_in = request(
            dir,
            &url,
            &json!({"op":"login","username":"winter+work@example.invalid","password":"changed"}),
        )?;
        assert_eq!(
            logged_in,
            json!({"account":{"username":"winter","nickname":"星雪"}})
        );
        let mut edit = saved.clone();
        edit["op"] = json!("saveProfile");
        for op in [edit, json!({"op":"profile","authorId":""})] {
            let result = request(dir, &url, &op)?;
            assert!(result["profile"].get("email").is_none());
            assert_eq!(result["profile"]["avatar"], saved["avatar"]);
            assert_eq!(result["profile"]["signature"], saved["signature"]);
        }
        let result = client(dir, &url)?.heart(
            &"0".repeat(32),
            &json!({"hearted":true}),
            dir,
            &dir.join("reply"),
        );
        assert_eq!(result.unwrap_err().to_string(), "登录已过期，请重新登录");
        assert!(load(dir, &url)?.is_none());
        let email = "winter+work@example.invalid";
        let sent = request(
            dir,
            &url,
            &json!({
                "op":"sendResetCode","email":email,"captchaId":"a".repeat(32),"captchaCode":"QR51"
            }),
        )?;
        assert_eq!(sent, json!({"sent":true,"retryAfter":60}));
        let checked = request(
            dir,
            &url,
            &json!({
                "op":"checkResetCode","email":email,"emailCode":"098765"
            }),
        )?;
        assert_eq!(checked, json!({"verified":true}));
        assert!(load(dir, &url)?.is_none());
        let reset = request(
            dir,
            &url,
            &json!({
                "op":"resetPassword","email":email,"emailCode":"098765","newPassword":secret
            }),
        )?;
        assert_eq!(reset, registered);
        assert_eq!(
            request(dir, &url, &json!({"op":"logout"}))?,
            json!({"account":null})
        );
        assert!(load(dir, &url)?.is_none());
        listener.join().unwrap();
        update(dir, &url, None, Some(&format!("ws1_{}", "e".repeat(64))))?;
        assert_eq!(
            request(dir, &url, &json!({"op":"logout"}))?,
            json!({"account":null})
        );
        assert!(load(dir, &url)?.is_none());
        Ok(())
    }
}
