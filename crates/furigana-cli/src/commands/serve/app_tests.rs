//! 組み立てた app を実際に HTTP で呼ぶ test (layer の順と経路)

use super::metrics::ServerMetrics;
use super::types::AppState;
use super::*;

use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::RwLock;

fn state(tag: &str) -> AppState {
    let mut f = Furigana::minimal().unwrap();
    f.add_reading("猫", "ネコ");
    f.add_reading("犬", "イヌ");
    f.add_reading("鳥", "トリ");
    let data = std::env::temp_dir().join(format!("furigana_app_{}_{tag}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    AppState {
        furigana: Arc::new(RwLock::new(Arc::new(f))),
        tokens: Arc::new(Vec::new()),
        admin_tokens: Arc::new(vec!["adm".to_string()]),
        paths: Arc::new(Paths {
            config_file: data.join("config.toml"),
            data_dir: data,
        }),
        metrics: Arc::new(ServerMetrics::default()),
        estimate_accent: false,
        accent_lexicon: false,
        dict_excludes: Arc::new(Vec::new()),
    }
}

async fn start(cfg: Config, state: AppState) -> (String, RetainKeys) {
    let (app, retain) = build_app(&cfg, &state).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    (url, retain)
}

fn config(per_second: u64, burst: u32, trust_proxy: bool) -> Config {
    let mut cfg = Config::default();
    cfg.rate_limit.per_second = per_second;
    cfg.rate_limit.burst_size = burst;
    cfg.rate_limit.trust_proxy_headers = trust_proxy;
    cfg
}

#[tokio::test]
async fn every_mode_converts_and_the_name_hint_reaches_tts() {
    let (url, retain) = start(config(1000, 100, false), state("modes")).await;
    let client = reqwest::Client::new();
    for (mode, expected) in [
        ("hiragana", "ねこ"),
        ("ruby", "{猫|ねこ}"),
        ("romaji", "neko"),
        ("romaji-kunrei", "neko"),
        ("kanji", "猫"),
        ("tts", "ねこ"),
    ] {
        let body = client
            .post(format!("{url}/furigana"))
            .json(&serde_json::json!({"text": "猫", "mode": mode, "name": "0"}))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(
            body.contains(&format!("\"result\":\"{expected}")),
            "{mode}: {body}"
        );
    }
    retain();
}

#[tokio::test]
async fn limited_requests_are_counted_and_still_carry_cors_headers() {
    for trust_proxy in [false, true] {
        let st = state(if trust_proxy { "proxy" } else { "peer" });
        // 解析器の用意を先に済ませる (遅い CI では最初の変換が 1 秒を超え、 枠が 1 件戻ってしまう)
        let _ = st.furigana.read().await.to_hiragana("a");
        let (url, retain) = start(config(1, 2, trust_proxy), st.clone()).await;
        let client = reqwest::Client::new();
        // 途中で枠が戻っても落ちないよう、 最初に断られるまで呼ぶ
        let mut last = None;
        for _ in 0..20 {
            let res = client
                .get(format!("{url}/furigana?text=a"))
                .header("origin", "http://example.test")
                .header("x-forwarded-for", "203.0.113.9")
                .send()
                .await
                .unwrap();
            let limited = res.status() == 429;
            last = Some(res);
            if limited {
                break;
            }
        }
        let last = last.unwrap();
        assert_eq!(last.status(), 429);
        assert!(last.headers().contains_key("access-control-allow-origin"));
        assert!(st
            .metrics
            .render()
            .contains("furigana_rate_limited_total 1"));
        retain();
    }
}

#[tokio::test]
async fn reload_keeps_the_current_dictionary_when_the_new_one_is_nearly_empty() {
    let st = state("reload");
    let (url, _retain) = start(config(1000, 100, false), st.clone()).await;
    let res = reqwest::Client::new()
        .post(format!("{url}/admin/reload"))
        .header("x-api-key", "adm")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 500);
    assert!(res.text().await.unwrap().contains("too small"));
    assert_eq!(st.furigana.read().await.to_hiragana("猫"), "ねこ");
}

#[test]
fn zero_requests_per_second_is_rejected() {
    assert!(build_app(&config(0, 1, false), &state("zero")).is_err());
}
