//! 软件 ID 清单的 S3 拉取：私有内网 S3 兼容存储（MinIO 等），
//! path-style + 纯 HTTP（与内网明文 MQTT/FTP 同策略，不引入 TLS 栈）。
//!
//! 只实现 ListObjectsV2 的最小客户端：
//! - SigV4 头签名（通用实现，AWS 官方测试向量锁定正确性）
//! - `CommonPrefixes` XML 提取（Delimiter='/' 下「目录」= 公共前缀）
//! - continuation-token 分页（页数上限 [`MAX_PAGES`] 防异常服务端死循环）
//!
//! 语义与 [`crate::software::fetch_ftp_ids`] 对齐：`None` = 所有厂别都失败
//! （调用方保留旧清单）；`Some` = 至少一个厂别成功（可为空表）。
//! ak/sk 均为空时按匿名请求（不发 Authorization，适配只读公开的私有桶）。

use crate::software::FACTORIES;
use crate::store::Settings;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read as _;
use std::time::Duration;

/// SigV4 固定 region：私有 MinIO 等兼容实现不校验 region，us-east-1 是通用惯例
const S3_REGION: &str = "us-east-1";
/// 每页条数上限（ListObjectsV2 协议默认值）
const MAX_KEYS: u32 = 1000;
/// 分页页数上限：MAX_KEYS 条/页 × 100 页 = 10 万前缀封顶，防异常服务端无限分页
const MAX_PAGES: usize = 100;
/// 连接/请求整体超时（与软件ID FTP 的 30s 同策略）
const S3_TIMEOUT: Duration = Duration::from_secs(30);
/// 响应体读取上限：1000 条 CommonPrefixes 约 100KB，留余量（防泄漏守则同源）
const MAX_BODY: u64 = 256 * 1024;
/// 空 payload 的 SHA-256（GET 请求 body 恒为空，固定此值）
const EMPTY_BODY_SHA256: &str =
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// SHA-256 → 小写 hex
fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    hex_lower(&digest)
}

/// HMAC-SHA256（SigV4 密钥派生链专用；HMAC 接受任意长度密钥，expect 只可能是 bug）
fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// SigV4 规范编码：RFC 3986 unreserved（字母数字 `-_.~`）不编码，其余全部
/// 大写 %XX。`encode_slash=false` 用于 canonical URI（`/` 保留），query 值
/// 必须传 true（`/` → %2F，与 AWS SDK 行为一致）。
fn uri_encode(input: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b'/' if !encode_slash => out.push('/'),
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

/// SigV4 凭据与范围（打包避免签名函数参数过多）
struct SigContext<'a> {
    ak: &'a str,
    sk: &'a str,
    region: &'a str,
    service: &'a str,
}

/// 计算 SigV4 Authorization 头。
///
/// `headers` 为参与签名的头（名称须已小写、按字典序排列；Host 由调用方传
/// URL 的 authority——实际请求的 Host 头由 HTTP 客户端按同一 URL 生成，必然
/// 一致）。payload 恒为空体（GET），即 [`EMPTY_BODY_SHA256`]。
fn sigv4_authorization(
    ctx: &SigContext<'_>,
    method: &str,
    canonical_uri: &str,
    canonical_query: &str,
    amz_date: &str,
    headers: &[(&str, &str)],
) -> String {
    let canonical_headers: String = headers
        .iter()
        .map(|(k, v)| format!("{k}:{v}\n"))
        .collect();
    let signed_headers = headers
        .iter()
        .map(|(k, _)| *k)
        .collect::<Vec<_>>()
        .join(";");

    // ⚠️ canonical headers（每行已带 \n）之后必须再接一个空行再写 signed
    // headers——SigV4 规范要求，漏掉空行签名必错（已由 botocore 官方实现
    // 交叉验证锁定）
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{EMPTY_BODY_SHA256}"
    );
    // scope 的日期取 amz_date 前 8 位（YYYYMMDD）
    let ymd = &amz_date[..8.min(amz_date.len())];
    let scope = format!("{ymd}/{}/{}/aws4_request", ctx.region, ctx.service);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    // 密钥派生链：AWS4<sk> → ymd → region → service → "aws4_request"
    let mut key_material = format!("AWS4{}", ctx.sk).into_bytes();
    for part in [ymd, ctx.region, ctx.service, "aws4_request"] {
        let derived = hmac_sha256(&key_material, part.as_bytes());
        key_material.clear();
        key_material.extend_from_slice(&derived);
    }
    let signature = hex_lower(&hmac_sha256(&key_material, string_to_sign.as_bytes()));

    format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        ctx.ak
    )
}

/// 当前 UTC 时间 → (x-amz-date, scope 日期)
fn amz_date_now() -> (String, String) {
    let now = chrono::Utc::now();
    (
        now.format("%Y%m%dT%H%M%SZ").to_string(),
        now.format("%Y%m%d").to_string(),
    )
}

/// 一次 ListObjectsV2 请求的全部要素：URL、参与签名的 Host、canonical URI、
/// canonical query（URL query 与签名共用同一编码结果，保证字节一致）。
#[derive(Debug)]
struct ListRequest {
    url: String,
    host: String,
    canonical_uri: String,
    canonical_query: String,
}

/// 构造 ListObjectsV2 请求（path-style：`http://host/bucket/?...`）。
///
/// endpoint 形如 `http://10.0.0.1:9000`（不带 scheme 默认 http；显式 https
/// 会报错——本构建按内网明文策略裁掉了 TLS 栈）。prefix 须为调用方规范化后
/// 的 `base/factory/` 形式。
fn build_list_request(
    endpoint: &str,
    bucket: &str,
    prefix: &str,
    continuation: Option<&str>,
) -> Result<ListRequest, String> {
    let endpoint = endpoint.trim();
    let (scheme, rest) = match endpoint.split_once("://") {
        Some((s, r)) => (s.to_ascii_lowercase(), r),
        None => ("http".to_string(), endpoint),
    };
    if scheme != "http" {
        return Err(format!(
            "endpoint 须为 http://（内网明文策略，本构建无 TLS 栈）：{endpoint}"
        ));
    }
    // authority 到第一个 '/' 截断；带路径的 endpoint 不支持（MinIO 挂在根）
    let authority = rest.split('/').next().unwrap_or(rest).trim_end_matches('.');
    if authority.is_empty() {
        return Err(format!("endpoint 缺少主机名：{endpoint}"));
    }

    let bucket = bucket.trim();
    if bucket.is_empty() {
        return Err("bucket 未配置".to_string());
    }
    // S3 桶名字符集轻校验：防止把 '/''?' 等拼进 URL path 破坏结构
    if !bucket
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return Err(format!("bucket 含非法字符（仅允许字母数字 . -）：{bucket}"));
    }

    // query 参数按名称字典序排（SigV4 要求）：
    // continuation-token < delimiter < list-type < max-keys < prefix
    let max_keys = MAX_KEYS.to_string();
    let mut pairs: Vec<(&str, &str)> = vec![
        ("delimiter", "/"),
        ("list-type", "2"),
        ("max-keys", &max_keys),
        ("prefix", prefix),
    ];
    if let Some(t) = continuation {
        pairs.push(("continuation-token", t));
    }
    pairs.sort();
    let canonical_query = pairs
        .iter()
        .map(|(k, v)| format!("{}={}", uri_encode(k, true), uri_encode(v, true)))
        .collect::<Vec<_>>()
        .join("&");

    Ok(ListRequest {
        // path 统一带尾斜杠：`/bucket/` 既是 URL path 也是 canonical URI，
        // 避开 S3 path-style 根操作「URL 无尾斜杠但签名要补」的特判
        url: format!("{scheme}://{authority}/{bucket}/?{canonical_query}"),
        host: authority.to_string(),
        canonical_uri: format!("/{bucket}/"),
        canonical_query,
    })
}

/// 对单个厂别前缀列举「目录」（CommonPrefixes），含分页。
fn list_common_prefixes(
    agent: &ureq::Agent,
    cfg: &Settings,
    prefix: &str,
) -> Result<Vec<String>, String> {
    // ak/sk 均为空 → 匿名请求（不发 Authorization，适配只读公开的私有桶）
    let anonymous = cfg.s3_ak.trim().is_empty() && cfg.s3_sk.trim().is_empty();
    let mut token: Option<String> = None;
    let mut dirs = Vec::new();
    for _page in 0..MAX_PAGES {
        let lr = build_list_request(&cfg.s3_endpoint, &cfg.s3_bucket, prefix, token.as_deref())?;
        // 每页重新签名：continuation-token 变化会改变 canonical query
        let (amz_date, _ymd) = amz_date_now();
        let headers = [
            ("host", lr.host.as_str()),
            ("x-amz-content-sha256", EMPTY_BODY_SHA256),
            ("x-amz-date", amz_date.as_str()),
        ];
        let mut req = agent
            .get(&lr.url)
            .set("x-amz-content-sha256", EMPTY_BODY_SHA256)
            .set("x-amz-date", &amz_date);
        if !anonymous {
            let ctx = SigContext {
                ak: cfg.s3_ak.trim(),
                sk: cfg.s3_sk.trim(),
                region: S3_REGION,
                service: "s3",
            };
            let auth = sigv4_authorization(
                &ctx,
                "GET",
                &lr.canonical_uri,
                &lr.canonical_query,
                &amz_date,
                &headers,
            );
            req = req.set("Authorization", &auth);
        }
        // ureq 对非 2xx 返回 Err：压成简短文案（403/404/超时一眼可辨）
        let resp = req.call().map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("HTTP {code}"),
            other => format!("{other}"),
        })?;
        let xml = read_body_limited(resp)?;
        dirs.extend(parse_common_prefixes(&xml));

        let truncated = xml_all(&xml, "IsTruncated")
            .first()
            .map(|s| s.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if !truncated {
            return Ok(dirs);
        }
        // 服务器声明截断却不给续页 token：以已取得的结果收尾，防死循环
        let Some(next) = xml_all(&xml, "NextContinuationToken")
            .into_iter()
            .next()
            .map(|t| xml_unescape(&t))
        else {
            return Ok(dirs);
        };
        token = Some(next);
    }
    log::warn!("软件ID S3 {prefix} 超过 {MAX_PAGES} 页，结果截断");
    Ok(dirs)
}

/// 读取响应体，上限 [`MAX_BODY`]（超限截断——异常服务端下宁可少报也不撑爆内存）
fn read_body_limited(resp: ureq::Response) -> Result<String, String> {
    let mut buf = Vec::new();
    resp.into_reader()
        .take(MAX_BODY)
        .read_to_end(&mut buf)
        .map_err(|e| format!("读取响应失败: {e}"))?;
    String::from_utf8(buf).map_err(|_| "响应体非 UTF-8".to_string())
}

/// 提取 XML 中所有 `<tag>…</tag>` 的内容（按出现顺序；S3 ListObjects 响应
/// 标签名固定无前缀，直接精确匹配即可）
fn xml_all(xml: &str, tag: &str) -> Vec<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        let Some(j) = after.find(&close) else { break };
        out.push(after[..j].to_string());
        rest = &after[j + close.len()..];
    }
    out
}

/// XML 基本实体反转义（Prefix/Token 里可能出现的五个命名实体；`&amp;` 最后
/// 替换，避免二次解包）
fn xml_unescape(input: &str) -> String {
    input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// 从 ListObjectsV2 响应提取全部 CommonPrefixes（已反转义）
fn parse_common_prefixes(xml: &str) -> Vec<String> {
    xml_all(xml, "Prefix")
        .into_iter()
        .map(|p| xml_unescape(&p))
        .collect()
}

/// 公共前缀 → 软件 ID：取最后一段非空文本
/// （`pypi/log/ha01/ID001/` → `ID001`，与 FTP 版「取 nlst 末段」同宽容度）
fn id_from_prefix(prefix: &str) -> Option<String> {
    prefix.rsplit('/').find(|s| !s.is_empty()).map(str::to_string)
}

/// 拉取全部厂别的软件 ID 清单（S3 版，对齐 [`crate::software::fetch_ftp_ids`]）：
/// `None` = 所有厂别失败（保留旧清单）；`Some` = 至少一个厂别成功（可为空表）。
pub fn fetch_s3_ids(cfg: &Settings) -> Option<BTreeMap<String, Vec<String>>> {
    let endpoint = cfg.s3_endpoint.trim();
    let bucket = cfg.s3_bucket.trim();
    if endpoint.is_empty() || bucket.is_empty() {
        log::warn!("软件ID S3 endpoint/bucket 未配置，跳过拉取");
        return None;
    }
    let base = cfg.s3_prefix.trim().trim_matches('/').to_string();
    let agent = ureq::AgentBuilder::new().timeout(S3_TIMEOUT).build();

    let mut result = BTreeMap::new();
    let mut fetched_any = false;
    for factory in FACTORIES {
        let prefix = if base.is_empty() {
            format!("{factory}/")
        } else {
            format!("{base}/{factory}/")
        };
        match list_common_prefixes(&agent, cfg, &prefix) {
            Ok(dirs) => {
                fetched_any = true;
                let mut ids: Vec<String> = dirs
                    .iter()
                    .filter_map(|p| id_from_prefix(p))
                    .collect();
                if !ids.is_empty() {
                    ids.sort();
                    ids.dedup();
                    result.insert(factory.to_string(), ids);
                }
            }
            Err(e) => {
                // 该厂别失败 → 跳过（对齐 FTP 版 except continue）
                log::warn!("软件ID S3 {prefix} 列举失败: {e}");
            }
        }
    }
    if fetched_any {
        Some(result)
    } else {
        None
    }
}

// ============================================
// 测试。注意：本仓库 tests 模块禁用 `use super::*` glob（rustc recursion
// limit 边角问题），一律显式 `super::` 路径。
// ============================================

#[cfg(test)]
mod tests {
    use crate::store::Settings;

    /// AWS SigV4 文档「Example: GET Object」官方向量（锁定签名算法正确性）。
    /// 同输入下 botocore（AWS 官方 SDK）输出一致，权威链：文档 = botocore = 本实现。
    #[test]
    fn sigv4_official_get_object_vector() {
        let ctx = super::SigContext {
            ak: "AKIAIOSFODNN7EXAMPLE",
            sk: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            region: "us-east-1",
            service: "s3",
        };
        let auth = super::sigv4_authorization(
            &ctx,
            "GET",
            "/test.txt",
            "",
            "20130524T000000Z",
            &[
                ("host", "examplebucket.s3.amazonaws.com"),
                ("range", "bytes=0-9"),
                ("x-amz-content-sha256", super::EMPTY_BODY_SHA256),
                ("x-amz-date", "20130524T000000Z"),
            ],
        );
        assert!(auth.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request"
        ));
        assert!(auth.contains("SignedHeaders=host;range;x-amz-content-sha256;x-amz-date"));
        assert!(
            auth.ends_with("Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"),
            "实际签名: {auth}"
        );
    }

    /// 生产形态向量：path-style + 带端口 host + ListObjectsV2 query + 三头部。
    /// 期望值来自 botocore 1.43（AWS 官方 SDK）对同一输入的完整签名流程输出，
    /// 与 [`fetch_s3_ids`] 实际发送的请求同构。
    #[test]
    fn sigv4_production_shape_vector() {
        let host = "10.0.0.1:9000";
        let ctx = super::SigContext {
            ak: "AKIAIOSFODNN7EXAMPLE",
            sk: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            region: "us-east-1",
            service: "s3",
        };
        let auth = super::sigv4_authorization(
            &ctx,
            "GET",
            "/my-bucket/",
            "delimiter=%2F&list-type=2&max-keys=1000&prefix=pypi%2Flog%2Fha01%2F",
            "20130524T000000Z",
            &[
                ("host", host),
                ("x-amz-content-sha256", super::EMPTY_BODY_SHA256),
                ("x-amz-date", "20130524T000000Z"),
            ],
        );
        assert!(
            auth.ends_with("Signature=6460e3fe3b4dc674b1193370f31c093d4b3eba70a3a2b045b554c44302c561f3"),
            "实际签名: {auth}"
        );
    }

    #[test]
    fn uri_encode_keeps_unreserved_and_optionally_slash() {
        assert_eq!(super::uri_encode("pypi/log/ha01/", true), "pypi%2Flog%2Fha01%2F");
        assert_eq!(super::uri_encode("/pypi/log", false), "/pypi/log");
        assert_eq!(super::uri_encode("a b&c=d", true), "a%20b%26c%3Dd");
        assert_eq!(super::uri_encode("a~b-c_d.e", true), "a~b-c_d.e");
    }

    #[test]
    fn build_list_request_shapes_query_sorted_and_encoded() {
        let lr = super::build_list_request(
            "http://10.0.0.1:9000",
            "my-bucket.1",
            "pypi/log/ha01/",
            Some("tok/en="),
        )
        .expect("合法输入");
        // 字典序：continuation-token < delimiter < list-type < max-keys < prefix
        assert_eq!(
            lr.canonical_query,
            "continuation-token=tok%2Fen%3D&delimiter=%2F&list-type=2&max-keys=1000&prefix=pypi%2Flog%2Fha01%2F"
        );
        assert_eq!(lr.canonical_uri, "/my-bucket.1/");
        assert_eq!(lr.host, "10.0.0.1:9000");
        assert!(lr.url.starts_with("http://10.0.0.1:9000/my-bucket.1/?"));
        assert!(lr.url.ends_with(&lr.canonical_query));
    }

    #[test]
    fn build_list_request_defaults_scheme_and_strips_trailing_slash() {
        let lr = super::build_list_request("10.0.0.1:9000/", "b", "x/", None).expect("合法输入");
        assert!(lr.url.starts_with("http://10.0.0.1:9000/b/?"));
    }

    #[test]
    fn build_list_request_rejects_bad_config() {
        assert!(super::build_list_request("", "b", "x/", None).is_err());
        assert!(super::build_list_request("http://host:9000", "", "x/", None).is_err());
        assert!(super::build_list_request("http://host:9000", "a/b", "x/", None).is_err());
        // https：本构建无 TLS 栈，显式报错而非静默失败
        let e = super::build_list_request("https://host:9000", "b", "x/", None)
            .expect_err("https 应报错");
        assert!(e.contains("http://"));
    }

    #[test]
    fn parse_common_prefixes_extracts_and_unescapes() {
        let xml = concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
            "<ListBucketResult><IsTruncated>false</IsTruncated>",
            "<Contents><Key>pypi/log/ha01/file.txt</Key></Contents>",
            "<CommonPrefixes><Prefix>pypi/log/ha01/ID001/</Prefix></CommonPrefixes>",
            "<CommonPrefixes><Prefix>pypi/log/ha01/A&amp;B/</Prefix></CommonPrefixes>",
            "</ListBucketResult>"
        );
        let dirs = super::parse_common_prefixes(xml);
        assert_eq!(dirs, vec!["pypi/log/ha01/ID001/", "pypi/log/ha01/A&B/"]);
        // IsTruncated / NextContinuationToken 提取路径
        let xml2 = xml.replace(
            "<IsTruncated>false</IsTruncated>",
            "<IsTruncated>true</IsTruncated><NextContinuationToken>1/3b+==</NextContinuationToken>",
        );
        assert_eq!(
            super::xml_all(&xml2, "IsTruncated").first().map(String::as_str),
            Some("true")
        );
        assert_eq!(
            super::xml_all(&xml2, "NextContinuationToken").first().map(String::as_str),
            Some("1/3b+==")
        );
    }

    #[test]
    fn id_from_prefix_takes_last_non_empty_segment() {
        assert_eq!(
            super::id_from_prefix("pypi/log/ha01/ID001/").as_deref(),
            Some("ID001")
        );
        assert_eq!(super::id_from_prefix("ID001/").as_deref(), Some("ID001"));
        assert_eq!(super::id_from_prefix("/"), None);
    }

    /// 未配置 endpoint/bucket → None（调用方保留旧清单，不弹空表）
    #[test]
    fn fetch_s3_ids_returns_none_without_config() {
        let cfg = Settings {
            s3_endpoint: String::new(),
            s3_bucket: String::new(),
            ..Settings::default()
        };
        assert!(super::fetch_s3_ids(&cfg).is_none());
        assert_eq!(super::MAX_KEYS, 1000);
        assert_eq!(super::EMPTY_BODY_SHA256.len(), 64);
    }
}
