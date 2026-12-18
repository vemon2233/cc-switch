//! 供应商真实测速命令
//!
//! 与连通性检查（stream_check，仅探测可达性）不同，本命令向供应商
//! 发送一条极小的真实流式模型请求（Anthropic 风格 `/v1/messages`），测量：
//! - TTFT（首 token 耗时，反映排队/思考启动延迟）
//! - 总耗时（反映完整生成速度）
//! 请求 max_tokens 限制为 8，费用可忽略。

use crate::app_config::AppType;
use crate::error::AppError;
use crate::store::AppState;
use serde::Serialize;
use tauri::State;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedTestResult {
    pub success: bool,
    pub http_status: Option<u16>,
    /// 首 token 耗时（毫秒）
    pub ttft_ms: Option<u64>,
    /// 请求总耗时（毫秒）
    pub total_ms: Option<u64>,
    /// 实际测试的模型
    pub model_used: String,
    pub error: Option<String>,
}

impl SpeedTestResult {
    fn failed(model_used: String, error: impl Into<String>) -> Self {
        Self {
            success: false,
            http_status: None,
            ttft_ms: None,
            total_ms: None,
            model_used,
            error: Some(error.into()),
        }
    }
}

/// 真实测速（单个供应商）。发一条 max_tokens=8 的流式小请求。
#[tauri::command]
pub async fn speed_test_provider(
    state: State<'_, AppState>,
    app_type: String,
    provider_id: String,
    model: Option<String>,
) -> Result<SpeedTestResult, AppError> {
    let app_type: AppType = app_type.parse()?;
    let provider = state
        .db
        .get_provider_rows(&app_type)?
        .get(&provider_id)?
        .ok_or_else(|| AppError::Message(format!("供应商 {provider_id} 不存在")))?
        .clone();

    let (base_url, api_key) = provider.resolve_usage_credentials(&app_type);
    if base_url.is_empty() {
        return Ok(SpeedTestResult::failed(
            String::new(),
            "base_url 为空（官方/OAuth 供应商无法直接测速）",
        ));
    }
    if api_key.is_empty() {
        return Ok(SpeedTestResult::failed(
            String::new(),
            "未配置 API Key",
        ));
    }

    // 模型优先级：显式指定 > 供应商 env 里配置的模型 > 无（不猜测默认模型）
    let env_model = provider
        .settings_config
        .pointer("/env/ANTHROPIC_MODEL")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let model_used = match model.or(env_model) {
        Some(m) if !m.is_empty() => m,
        _ => {
            return Ok(SpeedTestResult::failed(
                String::new(),
                "供应商未配置模型（ANTHROPIC_MODEL），无法测速。请先在供应商设置中填写模型。",
            ));
        }
    };

    let url = format!("{}/v1/messages", base_url.trim_end_matches('/'));

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|e| AppError::Message(format!("创建 HTTP 客户端失败: {e}")))?;

    let body = serde_json::json!({
        "model": model_used,
        "max_tokens": 8,
        "stream": true,
        "messages": [{ "role": "user", "content": "hi" }]
    });

    let start = std::time::Instant::now();
    let resp = client
        .post(&url)
        .header("x-api-key", &api_key)
        .header("authorization", format!("Bearer {api_key}"))
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json")
        .json(&body)
        .send()
        .await;

    let resp = match resp {
        Ok(r) => r,
        Err(e) => {
            return Ok(SpeedTestResult {
                total_ms: Some(start.elapsed().as_millis() as u64),
                ..SpeedTestResult::failed(model_used, format!("请求失败: {e}"))
            });
        }
    };

    let http_status = resp.status().as_u16();
    if http_status != 200 {
        let text = resp.text().await.unwrap_or_default();
        let short: String = text.chars().take(300).collect();
        return Ok(SpeedTestResult {
            http_status: Some(http_status),
            total_ms: Some(start.elapsed().as_millis() as u64),
            ..SpeedTestResult::failed(model_used, format!("HTTP {http_status}: {short}"))
        });
    }

    // 读流：TTFT = 收到第一段 SSE 数据的时间；读完整个流得到总耗时（8 token，代价可忽略）
    use futures::StreamExt;
    let mut stream = resp.bytes_stream();
    let mut ttft_ms = None;
    while let Some(chunk) = stream.next().await {
        if ttft_ms.is_none() {
            if let Ok(bytes) = &chunk {
                if !bytes.is_empty() {
                    ttft_ms = Some(start.elapsed().as_millis() as u64);
                }
            }
        }
    }

    Ok(SpeedTestResult {
        success: true,
        http_status: Some(http_status),
        ttft_ms,
        total_ms: Some(start.elapsed().as_millis() as u64),
        model_used,
        error: None,
    })
}
