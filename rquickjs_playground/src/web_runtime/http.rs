pub(crate) static HTTP_CLIENT_BUILDS: AtomicU64 = AtomicU64::new(0);
pub(crate) static HTTP_CLIENT_CACHE_HITS: AtomicU64 = AtomicU64::new(0);
pub(crate) static HTTP_CLIENT_CACHE_INVALIDATIONS: AtomicU64 = AtomicU64::new(0);
pub(crate) static HTTP_REQUEST_SUCCEEDED: AtomicU64 = AtomicU64::new(0);
pub(crate) static HTTP_REQUEST_FAILED: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpClientConfig {
    pub use_http_proxy: bool,
    pub use_socks5_proxy: bool,
    pub http_proxy: Option<String>,
    pub socks5_proxy: Option<String>,
    pub disable_tls_verify: bool,
    pub allow_private_network: bool,
    pub no_proxy: bool,
    pub timeout_seconds: u64,
    pub connect_timeout_seconds: u64,
    pub follow_redirects: bool,
    pub user_agent: Option<String>,
}

impl Default for HttpClientConfig {
    fn default() -> Self {
        Self {
            use_http_proxy: true,
            use_socks5_proxy: true,
            http_proxy: None,
            socks5_proxy: None,
            disable_tls_verify: false,
            allow_private_network: false,
            no_proxy: false,
            timeout_seconds: 30,
            connect_timeout_seconds: 15,
            follow_redirects: true,
            user_agent: None,
        }
    }
}

pub(crate) struct HttpClientState {
    config: HttpClientConfig,
    client: Option<Client>,
    client_config: Option<HttpClientConfig>,
    building: bool,
}

impl Default for HttpClientState {
    fn default() -> Self {
        Self {
            config: HttpClientConfig::default(),
            client: None,
            client_config: None,
            building: false,
        }
    }
}

pub(crate) fn http_req_pool() -> &'static Mutex<HashMap<u64, PendingTask>> {
    HTTP_REQ_POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn http_promise_cancel_senders() -> &'static Mutex<HashMap<u64, oneshot::Sender<()>>> {
    static HTTP_PROMISE_CANCEL_SENDERS: OnceLock<Mutex<HashMap<u64, oneshot::Sender<()>>>> =
        OnceLock::new();
    HTTP_PROMISE_CANCEL_SENDERS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn http_io_sem() -> &'static Arc<Semaphore> {
    HTTP_IO_SEM.get_or_init(|| Arc::new(Semaphore::new(HTTP_MAX_IN_FLIGHT)))
}

pub(crate) fn cleanup_stale_pending(
    pool: &mut HashMap<u64, PendingTask>,
    dropped_counter: &AtomicU64,
) {
    let now = Instant::now();
    let stale_items: Vec<(u64, PendingTaskMeta, u64)> = pool
        .iter()
        .filter_map(|(id, pending)| {
            if now.duration_since(pending.created_at) > PENDING_TASK_TTL {
                Some((
                    *id,
                    pending.meta.clone(),
                    now.duration_since(pending.created_at).as_millis() as u64,
                ))
            } else {
                None
            }
        })
        .collect();

    for (id, meta, elapsed_ms) in stale_items {
        if let Some(pending) = pool.remove(&id) {
            pending.task.abort();
            dropped_counter.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(
                "cleanup stale pending task: kind={}, id={}, elapsed_ms={}, label={}",
                meta.kind,
                id,
                elapsed_ms,
                meta.label
            );
        }
    }
}

pub(crate) fn cleanup_stale_pending_abort(
    pool: &mut HashMap<u64, PendingAbortTask>,
    dropped_counter: &AtomicU64,
) {
    let now = Instant::now();
    let stale_items: Vec<(u64, PendingAbortTaskMeta, u64)> = pool
        .iter()
        .filter_map(|(id, pending)| {
            if now.duration_since(pending.created_at) > PENDING_TASK_TTL {
                Some((
                    *id,
                    pending.meta.clone(),
                    now.duration_since(pending.created_at).as_millis() as u64,
                ))
            } else {
                None
            }
        })
        .collect();

    for (id, meta, elapsed_ms) in stale_items {
        if let Some(pending) = pool.remove(&id) {
            pending.task.abort();
            dropped_counter.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(
                "cleanup stale pending abort task: kind={}, id={}, elapsed_ms={}, label={}",
                meta.kind,
                id,
                elapsed_ms,
                meta.label
            );
        }
    }
}

fn header_truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn is_binary_content(content_type: &str) -> bool {
    let ct = content_type.to_lowercase();

    if ct.starts_with("text/")
        || ct.contains("json")
        || ct.contains("xml")
        || ct.contains("javascript")
    {
        return false;
    }

    if ct.starts_with("image/")
        || ct.starts_with("audio/")
        || ct.starts_with("video/")
        || ct.starts_with("font/")
        || ct.starts_with("multipart/")
    {
        return true;
    }

    static BINARY_PREFIXES: &[&str] = &[
        "application/octet-stream",
        "application/pdf",
        "application/zip",
        "application/gzip",
        "application/wasm",
        "application/vnd",
        "application/x-protobuf",
        "application/x-msgpack",
    ];

    BINARY_PREFIXES.iter().any(|&prefix| ct.starts_with(prefix))
}

fn should_auto_offload_response(headers: &reqwest::header::HeaderMap) -> bool {
    if let Some(content_disposition) = headers
        .get(reqwest::header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
    {
        let cd = content_disposition.to_ascii_lowercase();
        if cd.contains("attachment") {
            return true;
        }
    }

    if let Some(content_length) = headers
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
    {
        if content_length >= HTTP_AUTO_OFFLOAD_SIZE_THRESHOLD {
            return true;
        }
    }

    let content_type = headers
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();

    if content_type.is_empty() {
        return false;
    }

    if is_binary_content(&content_type) {
        return true;
    }

    false
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostFormDataPlan {
    kind: Option<String>,
    entries: Vec<HostFormDataEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostFormDataEntry {
    name: String,
    kind: String,
    value: Option<String>,
    data_b64: Option<String>,
    filename: Option<String>,
    content_type: Option<String>,
}

fn parse_host_formdata_plan(raw_json: &str) -> AnyResult<HostFormDataPlan> {
    let plan = serde_json::from_str::<HostFormDataPlan>(raw_json)
        .context(crate::tr!("failed-to-parse-host-formdata-plan-json"))?;
    if let Some(kind) = &plan.kind {
        if kind != "rquickjs-formdata-v1" {
            return Err(anyhow!(crate::tr!(
                "unsupported-formdata-plan-kind",
                kind = kind
            )));
        }
    }
    Ok(plan)
}

pub(crate) fn decode_host_base64(raw_b64: &str) -> AnyResult<Vec<u8>> {
    let raw = raw_b64.trim();
    BASE64_STANDARD
        .decode(raw)
        .or_else(|_| BASE64_URL_SAFE.decode(raw))
        .context(crate::tr!("failed-to-base64-decode-formdata-field"))
}

fn build_multipart_form(plan: HostFormDataPlan) -> AnyResult<MultipartForm> {
    let mut form = MultipartForm::new();
    for entry in plan.entries {
        if entry.kind.eq_ignore_ascii_case("text") {
            let value = entry
                .value
                .ok_or_else(|| anyhow!(crate::tr!("formdata-text-field-missing-value")))?;
            form = form.text(entry.name, value);
            continue;
        }

        if entry.kind.eq_ignore_ascii_case("binary") {
            let data_b64 = entry
                .data_b64
                .ok_or_else(|| anyhow!(crate::tr!("formdata-binary-field-missing-datab64")))?;
            let bytes = decode_host_base64(&data_b64)?;
            let mut part = MultipartPart::bytes(bytes);
            if let Some(filename) = entry.filename {
                part = part.file_name(filename);
            }
            if let Some(content_type) = entry
                .content_type
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                part = part.mime_str(content_type).map_err(|e| {
                    anyhow!(crate::tr!(
                        "failed-to-set-formdata-part-content-type",
                        e = e
                    ))
                })?;
            }
            form = form.part(entry.name, part);
            continue;
        }

        return Err(anyhow!(crate::tr!(
            "unsupported-formdata-field-type",
            arg0 = entry.kind
        )));
    }
    Ok(form)
}

fn http_client_state_cell() -> &'static Mutex<HttpClientState> {
    &HTTP_CLIENT_STATE
        .get_or_init(|| (Mutex::new(HttpClientState::default()), Condvar::new()))
        .0
}

fn http_client_state_condvar() -> &'static Condvar {
    &HTTP_CLIENT_STATE
        .get_or_init(|| (Mutex::new(HttpClientState::default()), Condvar::new()))
        .1
}

pub fn configure_http_client(config: HttpClientConfig) -> AnyResult<()> {
    let mut state = http_client_state_cell()
        .lock()
        .map_err(|_| anyhow!(crate::tr!("http-client-state-lock-is-poisoned")))?;
    if state.config != config {
        state.config = config.clone();
        HTTP_CLIENT_CACHE_INVALIDATIONS.fetch_add(1, Ordering::Relaxed);
    }
    // Keep the caller's configuration snapshot local as well. Runtime
    // creation may be followed immediately by restoration of the process
    // default while the runtime continues asynchronously.
    WORKER_HTTP_CONFIG.with(|current| *current.borrow_mut() = Some(config.clone()));
    WORKER_HTTP_CLIENT.with(|cached| {
        if cached
            .borrow()
            .as_ref()
            .map(|(cached_config, _)| cached_config)
            != Some(&config)
        {
            *cached.borrow_mut() = None;
        }
    });
    Ok(())
}

pub fn current_http_client_config() -> HttpClientConfig {
    if let Some(config) = WORKER_HTTP_CONFIG.with(|current| current.borrow().clone()) {
        return config;
    }
    http_client_state_cell()
        .lock()
        .map(|g| g.config.clone())
        .unwrap_or_default()
}

thread_local! {
    static WORKER_HTTP_CONFIG: std::cell::RefCell<Option<HttpClientConfig>> = const { std::cell::RefCell::new(None) };
    static WORKER_HTTP_CLIENT: std::cell::RefCell<Option<(HttpClientConfig, Client)>> = const { std::cell::RefCell::new(None) };
}

pub fn set_worker_http_config(config: HttpClientConfig) {
    WORKER_HTTP_CONFIG.with(|c| *c.borrow_mut() = Some(config.clone()));
    WORKER_HTTP_CLIENT.with(|cached| {
        if cached
            .borrow()
            .as_ref()
            .map(|(cached_config, _)| cached_config)
            != Some(&config)
        {
            *cached.borrow_mut() = None;
        }
    });
}

fn worker_http_config() -> HttpClientConfig {
    WORKER_HTTP_CONFIG.with(|c| {
        c.borrow()
            .clone()
            .unwrap_or_else(current_http_client_config)
    })
}

fn http_client() -> AnyResult<Client> {
    let worker_config = worker_http_config();
    {
        let state = http_client_state_cell()
            .lock()
            .map_err(|_| anyhow!(crate::tr!("http-client-state-lock-is-poisoned")))?;
        // Worker overrides are intentionally not inserted into the global
        // cache. They are short-lived and cannot contaminate another worker.
        if worker_config != state.config {
            drop(state);
            return worker_http_client(&worker_config);
        }
    }

    loop {
        let mut state = http_client_state_cell()
            .lock()
            .map_err(|_| anyhow!(crate::tr!("http-client-state-lock-is-poisoned")))?;
        if state.client_config.as_ref() == Some(&worker_config) {
            if let Some(client) = state.client.as_ref() {
                HTTP_CLIENT_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
                return Ok(client.clone());
            }
        }
        if state.building {
            state = http_client_state_condvar()
                .wait(state)
                .map_err(|_| anyhow!(crate::tr!("http-client-state-lock-is-poisoned")))?;
            drop(state);
            continue;
        }
        state.building = true;
        drop(state);

        let result = build_http_client_for_config(&worker_config);
        let mut state = http_client_state_cell()
            .lock()
            .map_err(|_| anyhow!(crate::tr!("http-client-state-lock-is-poisoned")))?;
        state.building = false;
        let config_changed = state.config != worker_config;
        match result {
            Ok(client) => {
                if config_changed {
                    http_client_state_condvar().notify_all();
                    continue;
                }
                state.client_config = Some(worker_config.clone());
                state.client = Some(client.clone());
                http_client_state_condvar().notify_all();
                return Ok(client);
            }
            Err(error) => {
                http_client_state_condvar().notify_all();
                return Err(error);
            }
        }
    }
}

fn worker_http_client(config: &HttpClientConfig) -> AnyResult<Client> {
    if let Some(client) = WORKER_HTTP_CLIENT.with(|cached| {
        cached
            .borrow()
            .as_ref()
            .filter(|(cached_config, _)| cached_config == config)
            .map(|(_, client)| client.clone())
    }) {
        HTTP_CLIENT_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
        return Ok(client);
    }

    let client = build_http_client_for_config(config)?;
    WORKER_HTTP_CLIENT.with(|cached| {
        *cached.borrow_mut() = Some((config.clone(), client.clone()));
    });
    Ok(client)
}

fn build_http_client_for_config(config: &HttpClientConfig) -> AnyResult<Client> {
    let client = build_http_client_ex(
        config,
        BuildHttpClientOptions {
            no_proxy: config.no_proxy,
            timeout: Some(Duration::from_secs(config.timeout_seconds.max(1))),
            connect_timeout: Some(Duration::from_secs(config.connect_timeout_seconds.max(1))),
            follow_redirects: Some(config.follow_redirects),
            user_agent: config.user_agent.clone(),
        },
    )?;
    HTTP_CLIENT_BUILDS.fetch_add(1, Ordering::Relaxed);
    Ok(client)
}

fn normalize_http_proxy_url(raw: &str) -> String {
    let value = raw.trim();
    if value.contains("://") {
        return value.to_string();
    }
    format!("http://{value}")
}

fn normalize_socks5_proxy_url(raw: &str) -> String {
    let value = raw.trim();
    if value.contains("://") {
        return value.to_string();
    }
    format!("socks5h://{value}")
}

/// 创建 `reqwest::Client` 时的额外选项（超时 / 直连 / 重定向 / UA）。
#[derive(Debug, Clone, Default)]
pub struct BuildHttpClientOptions {
    pub no_proxy: bool,
    pub timeout: Option<Duration>,
    pub connect_timeout: Option<Duration>,
    pub follow_redirects: Option<bool>,
    pub user_agent: Option<String>,
}

/// 按当前/指定全局配置创建 `reqwest::Client`。
pub fn build_http_client(config: &HttpClientConfig) -> AnyResult<Client> {
    build_http_client_ex(config, BuildHttpClientOptions::default())
}

/// 创建 HTTP 客户端（可覆盖直连、超时、重定向、UA）。
pub fn build_http_client_ex(
    config: &HttpClientConfig,
    options: BuildHttpClientOptions,
) -> AnyResult<Client> {
    let mut builder = Client::builder().timeout(options.timeout.unwrap_or(Duration::from_secs(30)));
    if let Some(connect_timeout) = options.connect_timeout {
        builder = builder.connect_timeout(connect_timeout);
    }
    if !options.follow_redirects.unwrap_or(true) {
        builder = builder.redirect(reqwest::redirect::Policy::none());
    }

    if options.no_proxy {
        builder = builder.no_proxy();
    } else if config.use_http_proxy {
        if let Some(proxy_raw) = config.http_proxy.as_deref() {
            let proxy_url = normalize_http_proxy_url(proxy_raw);
            let proxy = Proxy::all(&proxy_url).with_context(|| {
                crate::tr!("failed-to-parse-http-proxy-address", proxy_url = proxy_url)
            })?;
            builder = builder.proxy(proxy);
        } else if config.use_socks5_proxy {
            if let Some(proxy_raw) = config.socks5_proxy.as_deref() {
                let proxy_url = normalize_socks5_proxy_url(proxy_raw);
                let proxy = Proxy::all(&proxy_url).with_context(|| {
                    crate::tr!(
                        "failed-to-parse-socks5-proxy-address",
                        proxy_url = proxy_url
                    )
                })?;
                builder = builder.proxy(proxy);
            }
        }
    } else if config.use_socks5_proxy {
        if let Some(proxy_raw) = config.socks5_proxy.as_deref() {
            let proxy_url = normalize_socks5_proxy_url(proxy_raw);
            let proxy = Proxy::all(&proxy_url).with_context(|| {
                crate::tr!(
                    "failed-to-parse-socks5-proxy-address",
                    proxy_url = proxy_url
                )
            })?;
            builder = builder.proxy(proxy);
        }
    }

    if config.disable_tls_verify {
        builder = builder.danger_accept_invalid_certs(true);
    }
    if let Some(ua) = options.user_agent.as_ref().filter(|s| !s.is_empty()) {
        builder = builder.user_agent(ua);
    }

    let client = builder
        .build()
        .context(crate::tr!("failed-to-create-http-client"))?;
    Ok(client)
}

pub fn http_request_start(
    method: String,
    url: String,
    headers_json: String,
    body: Option<String>,
) -> String {
    {
        let mut pool = http_req_pool()
            .lock()
            .expect(&crate::tr!("failed-to-lock-http-request-pool"));
        cleanup_stale_pending(&mut pool, &HTTP_STALE_DROPS);
        if pool.len() >= HTTP_MAX_PENDING {
            return json!({ "ok": false, "error": crate::tr!("http-pending-queue-is-full") })
                .to_string();
        }
    }

    let id = HTTP_REQ_ID.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel::<String>();
    let sem = Arc::clone(http_io_sem());
    let request_label = format!("method={} url={}", method, url);

    let task = tokio::runtime::Handle::try_current()
        .unwrap()
        .spawn(async move {
            let permit = match timeout(Duration::from_secs(15), sem.acquire_owned()).await {
                Ok(Ok(permit)) => permit,
                Ok(Err(_)) => {
                    let _ = tx.send(
                        json!({ "ok": false, "error": crate::tr!("http-concurrency-controller-unavailable") })
                            .to_string(),
                    );
                    return;
                }
                Err(_) => {
                    let _ = tx.send(
                        json!({ "ok": false, "error": crate::tr!("timed-out-waiting-for-http-concurrency-permit") })
                            .to_string(),
                    );
                    return;
                }
            };
            let payload =
                match http_request_inner_async(method, url, headers_json, body, None).await {
                    Ok(payload) => payload,
                    Err(error) => json!({ "ok": false, "error": format!("{error:#}") }).to_string(),
                };
            drop(permit);
            let _ = tx.send(payload);
        });

    {
        let mut pool = http_req_pool()
            .lock()
            .expect(&crate::tr!("failed-to-lock-http-request-pool"));
        pool.insert(
            id,
            PendingTask {
                rx,
                task,
                created_at: Instant::now(),
                meta: PendingTaskMeta {
                    kind: "http",
                    label: request_label,
                },
            },
        );
    }

    json!({ "ok": true, "id": id }).to_string()
}

pub fn http_request_try_take(id: u64) -> String {
    let mut pool = http_req_pool()
        .lock()
        .expect(&crate::tr!("failed-to-lock-http-request-pool"));
    cleanup_stale_pending(&mut pool, &HTTP_STALE_DROPS);
    let Some(pending) = pool.get_mut(&id) else {
        return json!({ "ok": false, "error": crate::tr!("request-id-does-not-exist") })
            .to_string();
    };

    match pending.rx.try_recv() {
        Ok(result) => {
            pool.remove(&id);
            json!({ "ok": true, "done": true, "result": result }).to_string()
        }
        Err(TryRecvError::Empty) => json!({ "ok": true, "done": false }).to_string(),
        Err(TryRecvError::Disconnected) => {
            pool.remove(&id);
            json!({ "ok": false, "error": crate::tr!("request-execution-thread-panicked") })
                .to_string()
        }
    }
}

pub fn http_request_drop(id: u64) -> String {
    let mut pool = http_req_pool()
        .lock()
        .expect(&crate::tr!("failed-to-lock-http-request-pool"));
    let existed = if let Some(pending) = pool.remove(&id) {
        pending.task.abort();
        true
    } else {
        false
    };
    json!({ "ok": true, "dropped": existed }).to_string()
}

pub fn http_request_promise(
    ctx: Ctx<'_>,
    method: String,
    url: String,
    headers_json: String,
    body: Option<String>,
    body_native_buffer_id: Option<u64>,
) -> rquickjs::Result<QjsValue<'_>> {
    let id = HTTP_REQ_ID.fetch_add(1, Ordering::Relaxed);
    let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
    {
        let mut senders = http_promise_cancel_senders()
            .lock()
            .expect(&crate::tr!("failed-to-lock-http-promise-cancel-senders"));
        senders.insert(id, cancel_tx);
    }

    let future = async move {
        let sem = Arc::clone(http_io_sem());
        let permit = match timeout(Duration::from_secs(15), sem.acquire_owned()).await {
            Ok(Ok(permit)) => permit,
            Ok(Err(_)) => {
                return json!({ "ok": false, "error": crate::tr!("http-concurrency-controller-unavailable") })
                    .to_string();
            }
            Err(_) => {
                return json!({ "ok": false, "error": crate::tr!("timed-out-waiting-for-http-concurrency-permit") })
                    .to_string();
            }
        };

        let result = tokio::select! {
            biased;
            _ = cancel_rx => {
                Ok(json!({
                    "ok": false,
                    "error": crate::tr!("request-was-canceled"),
                    "canceled": true
                })
                .to_string())
            }
            r = http_request_inner_async(method, url, headers_json, body, body_native_buffer_id) => r,
        };

        drop(permit);

        match result {
            Ok(payload) => payload,
            Err(error) => json!({ "ok": false, "error": format!("{error:#}") }).to_string(),
        }
    };

    let promise = Promise::wrap_future(&ctx, future)?;
    let obj = promise.into_inner();
    if let Err(e) = obj.set("__hostRequestId", id) {
        http_promise_cancel_senders().lock().unwrap().remove(&id);
        return Err(e);
    }
    Ok(obj.into_value())
}

pub fn http_request_cancel(id: u64) -> String {
    let sender = http_promise_cancel_senders()
        .lock()
        .expect(&crate::tr!("failed-to-lock-http-promise-cancel-senders"))
        .remove(&id);
    let existed = if let Some(tx) = sender {
        let _ = tx.send(());
        HTTP_EVENT_CANCELED.fetch_add(1, Ordering::Relaxed);
        true
    } else {
        false
    };
    json!({ "ok": true, "canceled": existed }).to_string()
}

async fn http_request_inner_async(
    method: String,
    url: String,
    headers_json: String,
    body: Option<String>,
    body_native_buffer_id: Option<u64>,
) -> AnyResult<String> {
    let method =
        Method::from_bytes(method.as_bytes()).context(crate::tr!("failed-to-parse-http-method"))?;
    let request_started_at = Instant::now();
    ensure_http_target_allowed(&url).await?;
    let security_elapsed = request_started_at.elapsed();
    let mut headers_map = Map::new();
    let headers_value: Value = serde_json::from_str(&headers_json)
        .context(crate::tr!("failed-to-parse-http-headers-json"))?;
    let client_started_at = Instant::now();
    let client = http_client()?;
    let client_elapsed = client_started_at.elapsed();
    let mut offload_body_to_native = false;
    let mut formdata_body = false;
    let mut plain_headers: Vec<(String, String)> = Vec::new();

    let mut builder = client.request(method.clone(), &url);

    if let Value::Object(obj) = headers_value {
        for (key, value) in obj {
            if let Some(v) = value.as_str() {
                if key.eq_ignore_ascii_case(HTTP_OFFLOAD_BODY_HEADER) {
                    offload_body_to_native = header_truthy(v);
                    continue;
                }
                if key.eq_ignore_ascii_case(HTTP_FORMDATA_BODY_HEADER) {
                    formdata_body = header_truthy(v);
                    continue;
                }
                plain_headers.push((key, v.to_string()));
            }
        }
    }

    for (key, value) in plain_headers {
        if formdata_body && key.eq_ignore_ascii_case("content-type") {
            continue;
        }
        builder = builder.header(&key, value);
    }

    if formdata_body {
        let raw_plan =
            body.ok_or_else(|| anyhow!(crate::tr!("formdata-request-missing-body-payload")))?;
        let plan = parse_host_formdata_plan(&raw_plan)?;
        let form = build_multipart_form(plan)?;
        builder = builder.multipart(form);
    } else if let Some(native_buffer_id) = body_native_buffer_id {
        let bytes = native_buffer_take_raw(native_buffer_id).ok_or_else(|| {
            anyhow!(crate::tr!(
                "request-body-nativebufferid-does-not-exist",
                native_buffer_id = native_buffer_id
            ))
        })?;
        builder = builder.body(bytes);
    } else if let Some(content) = body {
        builder = builder.body(content);
    }

    let send_started_at = Instant::now();
    let response = match builder.send().await {
        Ok(response) => {
            HTTP_REQUEST_SUCCEEDED.fetch_add(1, Ordering::Relaxed);
            tracing::debug!(
                target: "http.performance",
                method = %method,
                url = %url,
                security_ms = security_elapsed.as_secs_f64() * 1000.0,
                client_ms = client_elapsed.as_secs_f64() * 1000.0,
                first_byte_ms = send_started_at.elapsed().as_secs_f64() * 1000.0,
                "HTTP response headers received"
            );
            response
        }
        Err(error) => {
            HTTP_REQUEST_FAILED.fetch_add(1, Ordering::Relaxed);
            return Err(error).context(crate::tr!("failed-to-send-http-request"));
        }
    };
    let auto_offload_body = should_auto_offload_response(response.headers());
    let status = response.status();
    let final_url = response.url().to_string();

    for (name, value) in response.headers() {
        let value_text = value
            .to_str()
            .context(crate::tr!("failed-to-parse-http-response-headers"))?
            .to_string();
        headers_map.insert(name.to_string(), Value::String(value_text));
    }

    if offload_body_to_native || auto_offload_body {
        let body_started_at = Instant::now();
        let body_bytes = response
            .bytes()
            .await
            .context(crate::tr!("failed-to-read-http-response-body-bytes"))?
            .to_vec();
        tracing::debug!(
            target: "http.performance",
            method = %method,
            url = %url,
            body_ms = body_started_at.elapsed().as_secs_f64() * 1000.0,
            total_ms = request_started_at.elapsed().as_secs_f64() * 1000.0,
            bytes = body_bytes.len(),
            "HTTP response body read"
        );

        let native_buffer_id = NATIVE_BUF_ID.fetch_add(1, Ordering::Relaxed);
        let body_len = body_bytes.len();

        {
            let mut pool = native_pool()
                .lock()
                .expect(&crate::tr!("failed-to-lock-native-buffer-pool"));
            pool.insert(native_buffer_id, NativeBufferEntry::new(body_bytes));
        }

        headers_map.insert(
            "x-rquickjs-host-offloaded".to_string(),
            Value::String("1".to_string()),
        );
        headers_map.insert(
            "x-rquickjs-host-native-buffer-id".to_string(),
            Value::String(native_buffer_id.to_string()),
        );

        return Ok(json!({
            "ok": true,
            "status": status.as_u16(),
            "statusText": status.canonical_reason().unwrap_or(""),
            "url": final_url,
            "headers": headers_map,
            "body": "",
            "offloaded": true,
            "nativeBufferId": native_buffer_id,
            "offloadedBytes": body_len
        })
        .to_string());
    }

    let body_started_at = Instant::now();
    let body_text = response
        .text()
        .await
        .context(crate::tr!("failed-to-read-http-response-body"))?;
    tracing::debug!(
        target: "http.performance",
        method = %method,
        url = %url,
        body_ms = body_started_at.elapsed().as_secs_f64() * 1000.0,
        total_ms = request_started_at.elapsed().as_secs_f64() * 1000.0,
        bytes = body_text.len(),
        "HTTP response body read"
    );

    Ok(json!({
        "ok": true,
        "status": status.as_u16(),
        "statusText": status.canonical_reason().unwrap_or(""),
        "url": final_url,
        "headers": headers_map,
        "body": body_text
    })
    .to_string())
}

async fn ensure_http_target_allowed(url: &str) -> AnyResult<()> {
    let config = worker_http_config();
    if config.allow_private_network {
        return Ok(());
    }

    let parsed =
        reqwest::Url::parse(url).with_context(|| crate::tr!("failed-to-parse-url", url = url))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow!(crate::tr!("url-missing-host", url = url)))?
        .trim();

    if host.eq_ignore_ascii_case("localhost") || host.to_ascii_lowercase().ends_with(".localhost") {
        return Err(anyhow!(crate::tr!("blocked-intranet-request", host = host)));
    }

    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_private_or_local_ip(ip) {
            return Err(anyhow!(crate::tr!("blocked-intranet-request", host = host)));
        }
        return Ok(());
    }

    let port = parsed.port_or_known_default().unwrap_or(80);
    let resolved = lookup_host((host, port))
        .await
        .with_context(|| crate::tr!("failed-to-parse-domain", host = host))?;
    for socket in resolved {
        if is_private_or_local_ip(socket.ip()) {
            return Err(anyhow!(crate::tr!("blocked-intranet-request", host = host)));
        }
    }

    Ok(())
}

fn is_private_or_local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ipv4) => is_private_or_local_ipv4(ipv4),
        IpAddr::V6(ipv6) => is_private_or_local_ipv6(ipv6),
    }
}

fn is_private_or_local_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || (a == 100 && (64..=127).contains(&b))
}

fn is_private_or_local_ipv6(ip: Ipv6Addr) -> bool {
    ip.is_loopback() || ip.is_unspecified() || ip.is_unique_local() || ip.is_unicast_link_local()
}
use super::*;
