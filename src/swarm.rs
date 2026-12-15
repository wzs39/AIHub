use crate::{base, check_gate, collab};
use serde_json::Value;
use std::{
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    time::Duration,
};

const PORT: u16 = 48264;
const MAX_REPLY: u64 = 8 * 1024 * 1024;

fn request(payload: &Value) -> Result<Value, String> {
    let path = base("LOCALAPPDATA").join("AIHubLite/swarm/service.json");
    let config =
        fs::read_to_string(path).map_err(|_| "协作服务尚未启动，请运行 tools/swarm/start.ps1")?;
    let config: Value = serde_json::from_str(&config).map_err(|_| "协作服务配置无效")?;
    let token = config["token"]
        .as_str()
        .filter(|value| {
            value.len() == 43
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
        .ok_or("协作服务凭证格式无效")?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, PORT));
    let timeout = Duration::from_secs(10);
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2))
        .map_err(|_| "无法连接协作服务，请检查 tools/swarm/start.ps1")?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    let body = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
    write!(
        stream,
        "POST /rpc HTTP/1.0\r\nHost: 127.0.0.1:{PORT}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .and_then(|_| stream.write_all(&body))
    .map_err(|e| format!("发送协作请求失败 · {e}"))?;

    let mut response = Vec::new();
    stream
        .take(MAX_REPLY + 1)
        .read_to_end(&mut response)
        .map_err(|e| format!("读取协作服务失败 · {e}"))?;
    if response.len() as u64 > MAX_REPLY {
        return Err("协作响应超过限制".into());
    }
    let separator = response
        .windows(4)
        .position(|bytes| bytes == b"\r\n\r\n")
        .ok_or("协作服务响应无效")?;
    let status = std::str::from_utf8(&response[..separator])
        .ok()
        .and_then(|header| header.split_ascii_whitespace().nth(1))
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or("协作服务状态无效")?;
    let value: Value =
        serde_json::from_slice(&response[separator + 4..]).map_err(|_| "协作服务响应格式无效")?;
    if !(200..300).contains(&status) {
        return Err(value["error"].as_str().unwrap_or("协作请求失败").to_owned());
    }
    Ok(value)
}

#[tauri::command]
pub async fn swarm_request(root: String, mut payload: Value) -> Result<Value, String> {
    collab::authorize_root(&root)?;
    let data = payload.as_object_mut().ok_or("协作请求格式无效")?;
    let op = data.get("op").and_then(Value::as_str).ok_or("缺少操作")?;
    match op {
        "submit" | "resume" | "message" | "research_prompt" | "accept_research" => check_gate()?,
        "list" | "status" | "pause" | "cancel" | "import" => {}
        _ => return Err("未知协作操作".into()),
    }
    data.insert("root".into(), Value::String(root));
    tauri::async_runtime::spawn_blocking(move || request(&payload))
        .await
        .map_err(|e| e.to_string())?
}
