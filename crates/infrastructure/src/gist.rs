//! Gist 手动/自动同步共用的纯服务。只同步经过验证的 watchlist.yaml，绝不安排自动上传。

use crate::{
    Error, Result,
    http::{HttpClient, JSON_BODY_LIMIT, read_body},
    storage::DataStore,
};
use chrono::{DateTime, FixedOffset};
use reqwest::{Method, Url, header::HeaderValue};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct GistCredentials {
    pub gist_id: String,
    token: String,
}
impl GistCredentials {
    pub fn new(gist_id: impl Into<String>, token: impl Into<String>) -> Result<Self> {
        let gist_id = gist_id.into().trim().to_owned();
        let token = token.into().trim().to_owned();
        if gist_id.is_empty()
            || gist_id.len() > 128
            || !gist_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(Error::Config("Gist ID 只能包含字母、数字或连字符".into()));
        }
        if token.is_empty() || HeaderValue::from_str(&format!("Bearer {token}")).is_err() {
            return Err(Error::Config("Gist 凭证为空或含控制字符".into()));
        }
        Ok(Self { gist_id, token })
    }
    pub fn from_config(config: &soara_domain::SyncConfig) -> Result<Self> {
        Self::new(&config.gist_id, &config.gist_token)
    }
}
impl std::fmt::Debug for GistCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GistCredentials")
            .field("gist_id", &"<redacted>")
            .field("token", &"<redacted>")
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct GistSnapshot {
    pub content: String,
    /// GitHub 的原始 RFC3339 字符串必须原样返回，供配置保存与精确比较。
    pub updated_at: String,
    pub html_url: Option<String>,
    /// 远端实际使用的文件名（保留大小写）；更新时必须按原名提交。
    pub file_name: String,
}
#[derive(Clone, Debug)]
pub struct GistUpload {
    pub updated_at: String,
    pub html_url: Option<String>,
    /// 本次更新使用的远端文件名（保留大小写）。
    pub file_name: String,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemoteRevision {
    Unknown,
    Unchanged,
    Newer,
    Older,
}

/// 比较远端时间，避免将不同字符串或较旧远端误判成“更新”。
pub fn compare_remote_timestamp(known: &str, remote: &str) -> RemoteRevision {
    if known.trim().is_empty() || remote.trim().is_empty() {
        return RemoteRevision::Unknown;
    }
    if known == remote {
        return RemoteRevision::Unchanged;
    }
    match (
        DateTime::parse_from_rfc3339(known),
        DateTime::parse_from_rfc3339(remote),
    ) {
        (Ok(known), Ok(remote)) => match remote.cmp(&known) {
            std::cmp::Ordering::Less => RemoteRevision::Older,
            std::cmp::Ordering::Equal => RemoteRevision::Unchanged,
            std::cmp::Ordering::Greater => RemoteRevision::Newer,
        },
        _ => RemoteRevision::Unknown,
    }
}
pub fn parsed_remote_timestamp(value: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(value).ok()
}

#[derive(Clone, Debug)]
pub struct GistClient {
    http: HttpClient,
    api_base: Url,
}
const WATCHLIST_FILE: &str = "watchlist.yaml";

impl GistClient {
    pub fn new(http: HttpClient) -> Self {
        Self {
            http,
            api_base: Url::parse("https://api.github.com/").unwrap(),
        }
    }
    /// 本地 mock 可以注入 http://127.0.0.1；生产使用 new() 的 HTTPS 地址。
    pub fn with_api_base(http: HttpClient, api_base: Url) -> Result<Self> {
        if !matches!(api_base.scheme(), "http" | "https") || api_base.cannot_be_a_base() {
            return Err(Error::Config("Gist API 地址无效".into()));
        }
        Ok(Self { http, api_base })
    }
    pub async fn fetch(
        &self,
        credentials: &GistCredentials,
        cancel: &CancellationToken,
    ) -> Result<GistSnapshot> {
        let root = self.fetch_document(credentials, cancel).await?;
        let (updated_at, html_url) = metadata(&root, "Gist 获取")?;
        let (file_name, file) = watchlist_file(&root)?
            .ok_or_else(|| Error::payload("Gist 获取", "未找到 watchlist.yaml"))?;
        let truncated = file
            .get("truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let content = if truncated || file.get("content").and_then(Value::as_str).is_none() {
            let raw = file
                .get("raw_url")
                .and_then(Value::as_str)
                .and_then(|s| Url::parse(s).ok())
                .ok_or_else(|| Error::payload("Gist 获取", "截断文件没有 raw_url"))?;
            self.validate_raw_url(&raw)?;
            // raw_url 请求绝不携带 Bearer token。共享 HTTP 客户端也不保存默认 Authorization。
            let bytes = self
                .http
                .bytes(
                    self.http.get(raw).header("Accept", "text/plain"),
                    "Gist 原文获取",
                    JSON_BODY_LIMIT,
                    cancel,
                )
                .await?;
            String::from_utf8(bytes)
                .map_err(|_| Error::payload("Gist 原文获取", "文件不是 UTF-8"))?
        } else {
            file.get("content")
                .and_then(Value::as_str)
                .unwrap()
                .to_owned()
        };
        if content.trim().is_empty() {
            return Err(Error::payload("Gist 获取", "watchlist.yaml 内容为空"));
        }
        let content = DataStore::canonicalize_text(&content)?;
        Ok(GistSnapshot {
            content,
            updated_at,
            html_url,
            file_name: file_name.to_owned(),
        })
    }

    async fn fetch_document(
        &self,
        credentials: &GistCredentials,
        cancel: &CancellationToken,
    ) -> Result<Value> {
        self.http
            .json(
                self.authorized(Method::GET, self.url(credentials)?, credentials),
                "Gist 获取",
                cancel,
            )
            .await
    }

    pub async fn upload(
        &self,
        credentials: &GistCredentials,
        yaml_text: &str,
        cancel: &CancellationToken,
    ) -> Result<GistUpload> {
        self.upload_if_unchanged(credentials, yaml_text, None, cancel)
            .await
    }
    /// 更新前确定远端文件原名；有同步基线时，还要检查远端时间是否变化。
    pub async fn upload_if_unchanged(
        &self,
        credentials: &GistCredentials,
        yaml_text: &str,
        expected_updated_at: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<GistUpload> {
        let content = DataStore::canonicalize_text(yaml_text)?;
        let remote = self.fetch_document(credentials, cancel).await?;
        let (updated_at, _) = metadata(&remote, "Gist 获取")?;
        let file = watchlist_file(&remote)?;
        if let Some(expected) = expected_updated_at.filter(|s| !s.is_empty())
            && (compare_remote_timestamp(expected, &updated_at) != RemoteRevision::Unchanged
                || file.is_none())
        {
            return Err(Error::SyncConflict);
        }
        let file_name = file.map_or(WATCHLIST_FILE, |(name, _)| name).to_owned();
        let mut files = serde_json::Map::new();
        files.insert(file_name.clone(), json!({"content": content}));
        // GitHub does not document conditional PATCH support for Gists.
        let request = self
            .authorized(Method::PATCH, self.url(credentials)?, credentials)
            .json(&json!({"files": Value::Object(files)}));
        let response = self
            .http
            .send_response(request, "Gist 上传", cancel)
            .await?;
        let status = response.status().as_u16();
        if !response.status().is_success() {
            if matches!(status, 409 | 412) {
                return Err(Error::SyncConflict);
            }
            if matches!(status, 400 | 422)
                && let Ok(bytes) = read_body(response, "Gist 上传", 8 * 1024, cancel).await
            {
                let reason = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|body| {
                        let message = body.get("message").and_then(Value::as_str)?;
                        match message {
                            "Validation Failed" => {
                                let files_invalid = body
                                    .get("errors")
                                    .and_then(Value::as_array)
                                    .is_some_and(|errors| {
                                        errors.iter().any(|error| {
                                            error.get("field").and_then(Value::as_str)
                                                == Some("files")
                                        })
                                    });
                                Some(if files_invalid {
                                    "参数校验失败：Gist 文件不符合要求（请确认 Gist 内存在 watchlist.yaml 且文件名一致）"
                                } else {
                                    "参数校验失败"
                                })
                            }
                            "Problems parsing JSON" => Some("请求格式无效"),
                            _ => None,
                        }
                    });
                if let Some(reason) = reason {
                    return Err(Error::HttpStatusReason {
                        operation: "Gist 上传".into(),
                        status,
                        reason,
                    });
                }
            }
            return Err(Error::HttpStatus {
                operation: "Gist 上传".into(),
                status,
            });
        }
        let bytes = read_body(response, "Gist 上传", JSON_BODY_LIMIT, cancel).await?;
        let root: Value = serde_json::from_slice(&bytes)
            .map_err(|_| Error::payload("Gist 上传", "响应不是有效 JSON"))?;
        let (updated_at, html_url) = metadata(&root, "Gist 上传")?;
        Ok(GistUpload {
            updated_at,
            html_url,
            file_name,
        })
    }
    fn authorized(
        &self,
        method: Method,
        url: Url,
        credentials: &GistCredentials,
    ) -> reqwest::RequestBuilder {
        let mut authorization = HeaderValue::from_str(&format!("Bearer {}", credentials.token))
            .expect("validated Gist credentials");
        authorization.set_sensitive(true);
        self.http
            .request(method, url)
            .header("Authorization", authorization)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
    }
    fn url(&self, credentials: &GistCredentials) -> Result<Url> {
        self.api_base
            .join(&format!("gists/{}", credentials.gist_id))
            .map_err(|_| Error::Config("Gist API 地址无效".into()))
    }
    fn validate_raw_url(&self, url: &Url) -> Result<()> {
        if !url.username().is_empty() || url.password().is_some() {
            return Err(Error::payload("Gist 获取", "raw_url 含有凭证"));
        }
        let production =
            url.scheme() == "https" && url.host_str() == Some("gist.githubusercontent.com");
        let mock = self.api_base.host_str().is_some_and(is_loopback_host)
            && url.host_str() == self.api_base.host_str()
            && url.scheme() == self.api_base.scheme()
            && url.port_or_known_default() == self.api_base.port_or_known_default();
        if !production && !mock {
            return Err(Error::payload(
                "Gist 获取",
                "raw_url 不是可信的 Gist 原文域名",
            ));
        }
        Ok(())
    }
}
fn watchlist_file(root: &Value) -> Result<Option<(&str, &Value)>> {
    let files = root
        .get("files")
        .and_then(Value::as_object)
        .ok_or_else(|| Error::payload("Gist 获取", "缺少文件列表"))?;
    let mut matches = files
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case(WATCHLIST_FILE));
    let file = matches.next();
    if matches.next().is_some() {
        return Err(Error::payload("Gist 获取", "存在多个同名 watchlist.yaml"));
    }
    Ok(file.map(|(name, value)| (name.as_str(), value)))
}
fn metadata(root: &Value, operation: &str) -> Result<(String, Option<String>)> {
    let timestamp = root
        .get("updated_at")
        .and_then(Value::as_str)
        .filter(|s| DateTime::parse_from_rfc3339(s).is_ok())
        .ok_or_else(|| Error::payload(operation, "缺少有效 updated_at"))?;
    let html = root
        .get("html_url")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok((timestamp.into(), html))
}
fn is_loopback_host(host: &str) -> bool {
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn revisions_use_actual_remote_timestamp() {
        assert_eq!(
            compare_remote_timestamp("2026-12-08T01:00:00Z", "2026-12-08T09:00:00+08:00"),
            RemoteRevision::Unchanged
        );
        assert_eq!(
            compare_remote_timestamp("2026-12-08T01:00:00Z", "2026-12-08T01:00:01Z"),
            RemoteRevision::Newer
        );
        assert_eq!(
            compare_remote_timestamp("2026-12-08T01:00:00Z", "2026-12-07T01:00:00Z"),
            RemoteRevision::Older
        );
        assert_eq!(
            compare_remote_timestamp("", "2026-12-08T01:00:00Z"),
            RemoteRevision::Unknown
        );
    }
    #[test]
    fn secrets_debug_and_raw_url_boundaries() {
        let credentials = GistCredentials::new("fixture-id", "fixture-token").unwrap();
        assert!(!format!("{credentials:?}").contains("fixture-token"));
        assert!(GistCredentials::new("../private", "token").is_err());
        let client =
            GistClient::new(HttpClient::new(&soara_domain::NetworkConfig::default()).unwrap());
        assert!(
            client
                .validate_raw_url(&Url::parse("https://evil.example/raw").unwrap())
                .is_err()
        );
        assert!(
            client
                .validate_raw_url(
                    &Url::parse(
                        "https://gist.githubusercontent.com/user/id/raw/version/watchlist.yaml"
                    )
                    .unwrap()
                )
                .is_ok()
        );
    }
}
