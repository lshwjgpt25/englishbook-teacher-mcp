use std::{env, net::IpAddr, path::PathBuf, time::Duration};

use anyhow::{Context, ensure};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode, Url, header::CONTENT_TYPE};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::{io::AsyncWriteExt, sync::Mutex};
use uuid::Uuid;

use crate::models::{
    Annotation, AnnotationType, AuthState, CreateParams, Item, PageItems, Summary, UpdateParams,
};

const MAX_UNDO_HISTORY: usize = 100;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    Input(&'static str),
    #[error("{0}")]
    Network(&'static str),
    #[error("后端返回 HTTP {status}：{message}")]
    Remote { status: StatusCode, message: String },
    #[error("后端响应格式与 EnglishBook API 不符，请检查后端地址和版本")]
    InvalidResponse,
    #[error("保存本地文件失败：{0}")]
    File(#[from] std::io::Error),
}

impl Error {
    fn remote_status(&self, expected: StatusCode) -> bool {
        matches!(self, Self::Remote { status, .. } if *status == expected)
    }
}

fn network_error(err: reqwest::Error) -> Error {
    if err.is_timeout() {
        Error::Network("连接或读取后端超时。如刚才执行了写入，请先查询批注确认结果。")
    } else if err.is_connect() {
        Error::Network("无法连接后端，请检查网络和后端地址")
    } else {
        Error::Network("后端连接中断。如刚才执行了写入，请先查询批注确认结果。")
    }
}

type Result<T> = std::result::Result<T, Error>;

pub struct Backend {
    base: Url,
    public: Client,
    username: Option<String>,
    password: Option<String>,
    download_dir: PathBuf,
    session: Mutex<Session>,
}

#[derive(Default)]
struct Session {
    client: Option<Client>,
    signed_out: bool,
    created: Vec<(Uuid, u16)>,
}

impl Backend {
    pub fn from_env() -> anyhow::Result<Self> {
        let raw_url = setting("ENGLISHBOOK_BASE_URL")?.context("请设置 ENGLISHBOOK_BASE_URL")?;
        let base = backend_url(&raw_url)?;
        let username = setting("ENGLISHBOOK_TEACHER_USERNAME")?
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        let password = match (
            setting("ENGLISHBOOK_TEACHER_PASSWORD")?,
            env::var_os("ENGLISHBOOK_TEACHER_PASSWORD_FILE"),
        ) {
            (Some(_), Some(_)) => anyhow::bail!("请只配置一种老师密码来源"),
            (Some(password), None) => Some(password),
            (None, Some(path)) => {
                let text = std::fs::read_to_string(path).context("无法读取老师密码文件")?;
                let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
                let text = text
                    .strip_suffix("\r\n")
                    .or_else(|| text.strip_suffix('\n'))
                    .unwrap_or(text);
                Some(text.to_owned())
            }
            (None, None) => None,
        };
        let download_dir = env::var_os("ENGLISHBOOK_DOWNLOAD_DIR")
            .map(PathBuf::from)
            .or_else(|| {
                dirs::download_dir()
                    .or_else(dirs::home_dir)
                    .map(|path| path.join("EnglishBook"))
            })
            .context("请设置 ENGLISHBOOK_DOWNLOAD_DIR")?;
        ensure!(
            download_dir.is_absolute(),
            "ENGLISHBOOK_DOWNLOAD_DIR 必须是绝对路径"
        );

        let public = http_client(&base, false)?;
        Ok(Self {
            base,
            public,
            username,
            password,
            download_dir,
            session: Mutex::new(Session::default()),
        })
    }

    pub fn url(&self, endpoint: &str) -> Url {
        self.base.join(endpoint).expect("使用固定的相对 API 路径")
    }

    pub async fn public_json<T: DeserializeOwned>(&self, endpoint: &str) -> Result<T> {
        response_json(send(self.public.get(self.url(endpoint))).await?).await
    }

    pub async fn summary(&self) -> Result<Summary> {
        self.public_json("api/annotations/summary").await
    }

    pub async fn page_items(&self, pages: Option<Vec<u16>>) -> Result<PageItems> {
        let pages = match pages {
            Some(pages) => pages,
            None => {
                let summary = self.summary().await?;
                if summary.pages.is_empty() {
                    return Ok(PageItems {
                        items: Vec::new(),
                        synced_at: summary.synced_at,
                    });
                }
                summary.pages.into_keys().collect()
            }
        };
        let pages = pages
            .iter()
            .map(u16::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let request = self
            .public
            .get(self.url("api/annotations"))
            .query(&[("pages", pages)]);
        response_json(send(request).await?).await
    }

    pub async fn login(&self) -> Result<AuthState> {
        self.start_session(&mut *self.session.lock().await).await
    }

    pub async fn logout(&self) -> Result<Value> {
        let mut session = self.session.lock().await;
        session.signed_out = true;
        session.created.clear();
        if let Some(client) = session.client.take() {
            response_json(send(client.post(self.url("api/auth/logout"))).await?).await
        } else {
            Ok(json!({"ok": true}))
        }
    }

    pub async fn session(&self) -> Result<Value> {
        let mut session = self.session.lock().await;
        let client = session.client.as_ref().unwrap_or(&self.public);
        let auth = self.auth_state(client).await?;
        if !auth.authenticated {
            session.client = None;
        }
        let mut result = json!(auth);
        result["credentialsConfigured"] =
            json!(self.password.as_ref().is_some_and(|p| !p.is_empty()));
        result["signedOut"] = json!(session.signed_out);
        Ok(result)
    }

    async fn auth_state(&self, client: &Client) -> Result<AuthState> {
        response_json(send(client.get(self.url("api/auth/me"))).await?).await
    }

    async fn start_session(&self, session: &mut Session) -> Result<AuthState> {
        let password = self.password.as_ref().filter(|p| !p.is_empty()).ok_or(Error::Input(
            "请在本地配置 ENGLISHBOOK_TEACHER_PASSWORD 或 ENGLISHBOOK_TEACHER_PASSWORD_FILE，再重启 MCP",
        ))?;
        let client =
            http_client(&self.base, true).map_err(|_| Error::Network("无法初始化后端连接"))?;
        let mut body = json!({"password": password});
        if let Some(username) = &self.username {
            body["username"] = json!(username);
        }
        let login: AuthState =
            response_json(send(client.post(self.url("api/auth/login")).json(&body)).await?).await?;
        if !login.authenticated || login.role != "teacher" {
            return Err(Error::InvalidResponse);
        }
        let auth = self.auth_state(&client).await?;
        if !auth.authenticated || auth.role != "teacher" {
            return Err(Error::Input(
                "后端未建立教师会话，请检查后端 Cookie 和 HTTPS 配置",
            ));
        }
        session.client = Some(client);
        session.signed_out = false;
        Ok(auth)
    }

    async fn authorized(
        &self,
        session: &mut Session,
        method: Method,
        endpoint: &str,
        body: Option<&Value>,
    ) -> Result<Response> {
        if session.signed_out {
            return Err(Error::Input("教师会话已退出，请先调用 teacher_login"));
        }
        if session.client.is_none() {
            self.start_session(session).await?;
        }
        let request = |client: &Client| {
            let request = client.request(method.clone(), self.url(endpoint));
            match body {
                Some(body) => request.json(body),
                None => request,
            }
        };
        let result = send(request(session.client.as_ref().unwrap())).await;
        if result
            .as_ref()
            .is_err_and(|err| err.remote_status(StatusCode::UNAUTHORIZED))
        {
            // The backend checks authorization before applying a mutation.
            session.client = None;
            self.start_session(session).await?;
            return send(request(session.client.as_ref().unwrap())).await;
        }
        result
    }

    pub async fn create<P: Serialize>(
        &self,
        kind: AnnotationType,
        input: CreateParams<P>,
    ) -> Result<Annotation> {
        let mut body = serde_json::to_value(input).map_err(|_| Error::Input("无法编码批注参数"))?;
        body["type"] = json!(kind);
        let mut session = self.session.lock().await;
        let res = self
            .authorized(&mut session, Method::POST, "api/annotations", Some(&body))
            .await?;
        let Item { item } = response_json(res).await?;
        if session.created.len() == MAX_UNDO_HISTORY {
            session.created.remove(0);
        }
        session.created.push((item.id, item.page_number));
        Ok(item)
    }

    pub async fn update(&self, input: UpdateParams) -> Result<Annotation> {
        let endpoint = format!("api/annotations/{}", input.id);
        let body = serde_json::to_value(input).map_err(|_| Error::Input("无法编码批注参数"))?;
        let res = self
            .authorized(
                &mut *self.session.lock().await,
                Method::PATCH,
                &endpoint,
                Some(&body),
            )
            .await?;
        let Item { item } = response_json(res).await?;
        Ok(item)
    }

    pub async fn delete(&self, id: Uuid) -> Result<Value> {
        let mut session = self.session.lock().await;
        let result = self.delete_item(&mut session, id).await?;
        session.created.retain(|(created_id, _)| *created_id != id);
        Ok(result)
    }

    async fn delete_item(&self, session: &mut Session, id: Uuid) -> Result<Value> {
        let endpoint = format!("api/annotations/{id}");
        response_json(
            self.authorized(session, Method::DELETE, &endpoint, None)
                .await?,
        )
        .await
    }

    pub async fn clear_page(&self, page: u16) -> Result<Value> {
        let mut session = self.session.lock().await;
        let endpoint = format!("api/annotations/page/{page}");
        let res = self
            .authorized(&mut session, Method::DELETE, &endpoint, None)
            .await?;
        let result = response_json(res).await?;
        session
            .created
            .retain(|(_, created_page)| *created_page != page);
        Ok(result)
    }

    pub async fn undo_create(&self) -> Result<Value> {
        let mut session = self.session.lock().await;
        let Some(&(id, page)) = session.created.last() else {
            return Ok(json!({"undone": false, "reason": "当前会话没有可撤销的创建记录"}));
        };
        let undone = match self.delete_item(&mut session, id).await {
            Ok(_) => true,
            Err(err) if err.remote_status(StatusCode::NOT_FOUND) => false,
            Err(err) => return Err(err),
        };
        session.created.pop();
        if undone {
            Ok(json!({"undone": true, "id": id, "pageNumber": page}))
        } else {
            Ok(json!({"undone": false, "id": id, "pageNumber": page, "reason": "该批注已被删除"}))
        }
    }

    pub async fn export(&self) -> Result<Value> {
        let response = self
            .authorized(
                &mut *self.session.lock().await,
                Method::GET,
                "api/annotations/export",
                None,
            )
            .await?;
        self.save(
            response,
            "englishbook-annotations",
            "json",
            "application/json",
        )
        .await
    }

    pub async fn download_pdf(&self) -> Result<Value> {
        let response = send(self.public.get(self.url("api/book/pdf"))).await?;
        self.save(response, "englishbook-textbook", "pdf", "application/pdf")
            .await
    }

    async fn save(
        &self,
        mut response: Response,
        stem: &str,
        extension: &str,
        mime: &str,
    ) -> Result<Value> {
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|header| header.to_str().ok())
            .and_then(|header| header.split(';').next());
        if content_type != Some(mime) {
            return Err(Error::InvalidResponse);
        }
        tokio::fs::create_dir_all(&self.download_dir).await?;
        let temporary = tempfile::NamedTempFile::new_in(&self.download_dir)?;
        let mut file = tokio::fs::File::from_std(temporary.reopen()?);
        let mut bytes = 0;
        while let Some(chunk) = response.chunk().await.map_err(network_error)? {
            file.write_all(&chunk).await?;
            bytes += chunk.len();
        }
        file.flush().await?;
        drop(file);
        let name = format!("{stem}-{}.{extension}", Uuid::new_v4());
        let path = self.download_dir.join(&name);
        temporary
            .persist_noclobber(&path)
            .map_err(|err| err.error)?;
        Ok(json!({"path": path.to_string_lossy(), "fileName": name, "bytes": bytes}))
    }
}

fn setting(name: &str) -> anyhow::Result<Option<String>> {
    match env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => anyhow::bail!("{name} 必须是有效的 Unicode 文本"),
    }
}

fn backend_url(raw: &str) -> anyhow::Result<Url> {
    let mut base = Url::parse(raw.trim()).context("ENGLISHBOOK_BASE_URL 不是有效的 URL")?;
    ensure!(
        base.host().is_some()
            && base.username().is_empty()
            && base.password().is_none()
            && base.query().is_none()
            && base.fragment().is_none(),
        "后端地址必须包含主机名，且不能包含登录信息、查询参数或片段"
    );
    let loopback = base.host_str().is_some_and(|host| {
        host == "localhost"
            || host
                .trim_matches(['[', ']'])
                .parse::<IpAddr>()
                .is_ok_and(|addr| addr.is_loopback())
    });
    ensure!(
        base.scheme() == "https" || (base.scheme() == "http" && loopback),
        "远端后端地址须使用 HTTPS。本机开发可使用 localhost 或环回 IP 上的 HTTP"
    );
    if !base.path().ends_with('/') {
        base.set_path(&format!("{}/", base.path()));
    }
    Ok(base)
}

fn http_client(base: &Url, cookies: bool) -> reqwest::Result<Client> {
    let builder = Client::builder()
        .cookie_store(cookies)
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(180))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never());
    if base.scheme() == "http" {
        builder.no_proxy().build()
    } else {
        builder.build()
    }
}

async fn send(request: RequestBuilder) -> Result<Response> {
    let response = request.send().await.map_err(network_error)?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    #[derive(Deserialize)]
    struct ApiError {
        error: String,
    }
    let message = if status.is_redirection() {
        "请将 ENGLISHBOOK_BASE_URL 设为最终后端地址".into()
    } else {
        response
            .json::<ApiError>()
            .await
            .map(|body| body.error.chars().take(300).collect())
            .unwrap_or_else(|_| {
                if status == StatusCode::SERVICE_UNAVAILABLE {
                    "后端服务暂不可用，请检查后端和数据库状态".into()
                } else {
                    "后端拒绝了请求".into()
                }
            })
    };
    Err(Error::Remote { status, message })
}

async fn response_json<T: DeserializeOwned>(response: Response) -> Result<T> {
    response.json().await.map_err(|err| {
        if err.is_decode() {
            Error::InvalidResponse
        } else {
            network_error(err)
        }
    })
}
