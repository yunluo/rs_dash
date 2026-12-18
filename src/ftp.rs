//! 极简同步 FTP 客户端（只实现本工具用到的子集：登录、PASV、NLST、MLST、QUIT）。
//!
//! 替代 suppaftp：后者经 lazy-regex 链入整个 regex 引擎栈，单为 FTP 就多占
//! 约 0.4MB 体积；这里用标准库 TcpStream 实现，语义与原用法保持一致。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

/// FTP 数据列表上限（防异常服务端塞爆内存；正常软件 ID 目录远小于此）
const MAX_LIST_BYTES: usize = 4 * 1024 * 1024;
/// 单条控制响应最大行数（多行响应防死循环）
const MAX_REPLY_LINES: usize = 200;

struct Reply {
    code: u16,
    lines: Vec<String>,
}

impl Reply {
    fn short(&self) -> String {
        let first = self.lines.first().map(String::as_str).unwrap_or("");
        format!("{} {first}", self.code)
    }
}

pub struct FtpClient {
    reader: BufReader<TcpStream>,
    peer: SocketAddr,
    timeout: Duration,
}

impl FtpClient {
    pub fn connect_timeout(addr: SocketAddr, timeout: Duration) -> Result<Self, String> {
        let stream = TcpStream::connect_timeout(&addr, timeout)
            .map_err(|e| format!("连接失败: {e}"))?;
        if let Err(e) = stream.set_read_timeout(Some(timeout)) {
            log::warn!("设置 FTP 读超时失败: {e}");
        }
        if let Err(e) = stream.set_write_timeout(Some(timeout)) {
            log::warn!("设置 FTP 写超时失败: {e}");
        }
        let peer = stream
            .peer_addr()
            .map_err(|e| format!("获取 FTP 对端地址失败: {e}"))?;
        let mut client = Self {
            reader: BufReader::new(stream),
            peer,
            timeout,
        };
        let welcome = client.read_reply()?;
        if welcome.code != 220 {
            return Err(format!("服务器未就绪: {}", welcome.short()));
        }
        Ok(client)
    }

    pub fn login(&mut self, user: &str, password: &str) -> Result<(), String> {
        let r = self.command(&format!("USER {user}"))?;
        match r.code {
            230 => Ok(()),
            331 => {
                let r = self.command(&format!("PASS {password}"))?;
                if r.code == 230 {
                    Ok(())
                } else {
                    Err(format!("登录失败: {}", r.short()))
                }
            }
            _ => Err(format!("登录失败: {}", r.short())),
        }
    }

    /// 进入被动模式并建立数据连接（PASV）。
    fn passive(&mut self) -> Result<TcpStream, String> {
        let r = self.command("PASV")?;
        if r.code != 227 {
            return Err(format!("PASV 失败: {}", r.short()));
        }
        let text = r.lines.join("\n");
        let mut addr = parse_pasv_addr(&text)?;
        // 个别服务器在 PASV 里回 0.0.0.0，按控制连接对端地址兜底
        if addr.ip().is_unspecified() {
            addr.set_ip(self.peer.ip());
        }
        let data = TcpStream::connect_timeout(&addr, self.timeout)
            .map_err(|e| format!("FTP 数据连接失败 {addr}: {e}"))?;
        let _ = data.set_read_timeout(Some(self.timeout));
        let _ = data.set_write_timeout(Some(self.timeout));
        Ok(data)
    }

    /// 列目录（NLST）：返回每行文件名（保留服务端返回的全路径/裸名）。
    pub fn nlst(&mut self, pathname: Option<&str>) -> Result<Vec<String>, String> {
        let mut data = self.passive()?;
        let cmd = match pathname {
            Some(p) => format!("NLST {p}"),
            None => "NLST".to_string(),
        };
        let prep = self.command(&cmd)?;
        if prep.code != 150 && prep.code != 125 {
            drop(data);
            return Err(format!("NLST 失败: {}", prep.short()));
        }
        let mut raw = Vec::new();
        let mut buf = [0u8; 8192];
        let read_result = loop {
            match data.read(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    if raw.len() + n > MAX_LIST_BYTES {
                        break Err("NLST 响应过大".to_string());
                    }
                    raw.extend_from_slice(&buf[..n]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => break Err(format!("读取 NLST 数据失败: {e}")),
            }
        };
        drop(data);
        // 无论数据读取成败都读掉完成响应，保持控制连接同步供后续厂别复用
        let done = self.read_reply();
        read_result?;
        let done = done?;
        if done.code != 226 && done.code != 250 {
            return Err(format!("NLST 未完成: {}", done.short()));
        }
        let text = String::from_utf8_lossy(&raw);
        Ok(text
            .lines()
            .map(|l| l.trim_end_matches('\r').to_string())
            .filter(|l| !l.is_empty())
            .collect())
    }

    /// 查询单个路径的 MLST 事实行（响应第 2 行）；服务器不支持返回 Err。
    pub fn mlst(&mut self, pathname: Option<&str>) -> Result<String, String> {
        let cmd = match pathname {
            Some(p) => format!("MLST {p}"),
            None => "MLST".to_string(),
        };
        let r = self.command(&cmd)?;
        if r.code != 250 {
            return Err(format!("MLST 不支持/失败: {}", r.short()));
        }
        match r.lines.get(1).map(|l| l.trim()) {
            Some(line) if !line.is_empty() => Ok(line.to_string()),
            _ => Err("MLST 响应格式异常".to_string()),
        }
    }

    pub fn quit(&mut self) -> Result<(), String> {
        let r = self.command("QUIT")?;
        if r.code == 221 {
            Ok(())
        } else {
            Err(format!("QUIT 响应异常: {}", r.short()))
        }
    }

    fn command(&mut self, cmd: &str) -> Result<Reply, String> {
        // 命令/密码中不可能出现换行；仍做一次清理防止协议注入
        let safe: String = cmd.chars().filter(|c| *c != '\r' && *c != '\n').collect();
        let stream = self.reader.get_mut();
        stream
            .write_all(format!("{safe}\r\n").as_bytes())
            .and_then(|_| stream.flush())
            .map_err(|e| format!("发送 FTP 命令失败: {e}"))?;
        self.read_reply()
    }

    fn read_line(&mut self) -> Result<String, String> {
        let mut line = String::new();
        let n = self
            .reader
            .read_line(&mut line)
            .map_err(|e| format!("读取 FTP 响应失败: {e}"))?;
        if n == 0 {
            return Err("FTP 服务器提前断开连接".to_string());
        }
        while line.ends_with('\n') || line.ends_with('\r') {
            line.pop();
        }
        Ok(line)
    }

    fn read_reply(&mut self) -> Result<Reply, String> {
        let first = self.read_line()?;
        if first.len() < 3 || !first.as_bytes()[..3].iter().all(|b| b.is_ascii_digit()) {
            return Err(format!("FTP 响应格式异常: {first}"));
        }
        let code: u16 = first[..3]
            .parse()
            .map_err(|_| format!("FTP 响应码非法: {first}"))?;
        let multiline = first.as_bytes().get(3) == Some(&b'-');
        let mut lines = vec![first];
        if multiline {
            loop {
                if lines.len() >= MAX_REPLY_LINES {
                    return Err("FTP 多行响应过长".to_string());
                }
                let line = self.read_line()?;
                // 终止行：任意三位数字码 + 空格（RFC 要求同码，但个别服务端会换码）
                let done = line.len() >= 4
                    && line.as_bytes()[..3].iter().all(|b| b.is_ascii_digit())
                    && line.as_bytes()[3] == b' ';
                lines.push(line);
                if done {
                    break;
                }
            }
        }
        Ok(Reply { code, lines })
    }
}

/// 从 PASV 响应文本中解析 `(h1,h2,h3,h4,p1,p2)`。
fn parse_pasv_addr(text: &str) -> Result<SocketAddr, String> {
    let b = text.as_bytes();
    let mut start = 0usize;
    while start < b.len() {
        if !b[start].is_ascii_digit() || (start > 0 && b[start - 1].is_ascii_digit()) {
            start += 1;
            continue;
        }
        let mut nums = [0u16; 6];
        let mut pos = start;
        let mut ok = true;
        for (idx, slot) in nums.iter_mut().enumerate() {
            let dstart = pos;
            while pos < b.len() && b[pos].is_ascii_digit() {
                pos += 1;
            }
            if pos == dstart {
                ok = false;
                break;
            }
            let Ok(v) = text[dstart..pos].parse::<u16>() else {
                ok = false;
                break;
            };
            if v > 255 {
                ok = false;
                break;
            }
            *slot = v;
            if idx < 5 {
                if pos >= b.len() || b[pos] != b',' {
                    ok = false;
                    break;
                }
                pos += 1;
            }
        }
        if ok && !(pos < b.len() && (b[pos].is_ascii_digit() || b[pos] == b',')) {
            let ip = Ipv4Addr::new(nums[0] as u8, nums[1] as u8, nums[2] as u8, nums[3] as u8);
            let port = (nums[4] << 8) | nums[5];
            return Ok(SocketAddr::new(IpAddr::V4(ip), port));
        }
        start += 1;
    }
    Err(format!("无法解析 PASV 响应: {text}"))
}

#[cfg(test)]
mod tests {
    use super::{parse_pasv_addr, FtpClient};
    use std::io::{BufRead, BufReader, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn parse_pasv_addr_forms() {
        let a = parse_pasv_addr("227 Entering Passive Mode (10,0,0,5,195,80).").unwrap();
        assert_eq!(a, "10.0.0.5:50000".parse::<SocketAddr>().unwrap());
        // 无括号/带空格文本中也能定位
        let b = parse_pasv_addr("227 ok 127,0,0,1,4,1").unwrap();
        assert_eq!(b, "127.0.0.1:1025".parse::<SocketAddr>().unwrap());
        assert!(parse_pasv_addr("227 Entering Passive Mode (999,0,0,1,4,1)").is_err());
        assert!(parse_pasv_addr("227 no numbers").is_err());
    }

    /// 起一个最小 mock FTP 服务端跑通登录 / PASV + NLST / MLST / QUIT
    fn spawn_mock_ftp() -> (SocketAddr, thread::JoinHandle<()>) {
        let ctrl = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = ctrl.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (stream, _) = ctrl.accept().unwrap();
            let mut writer = stream.try_clone().unwrap();
            let mut reader = BufReader::new(stream);
            writer.write_all(b"220 Ready\r\n").unwrap();
            let mut data_listener: Option<TcpListener> = None;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 {
                    break;
                }
                let cmd = line.trim_end().to_string();
                let upper = cmd.to_ascii_uppercase();
                if upper.starts_with("USER ") {
                    writer.write_all(b"331 Password required\r\n").unwrap();
                } else if upper.starts_with("PASS ") {
                    writer.write_all(b"230 Logged in\r\n").unwrap();
                } else if upper == "PASV" {
                    let l = TcpListener::bind("127.0.0.1:0").unwrap();
                    let p = l.local_addr().unwrap().port();
                    data_listener = Some(l);
                    let (a, b) = (p >> 8, p & 0xff);
                    writer
                        .write_all(format!("227 Entering Passive Mode (127,0,0,1,{a},{b})\r\n").as_bytes())
                        .unwrap();
                } else if upper.starts_with("NLST ") {
                    let dir = cmd[5..].trim();
                    if dir.ends_with("missing") {
                        writer.write_all(b"550 No such directory\r\n").unwrap();
                        data_listener = None;
                    } else {
                        writer.write_all(b"150 Opening data\r\n").unwrap();
                        let (mut data, _) = data_listener.take().unwrap().accept().unwrap();
                        data.write_all(b"/pypi/log/ha01/ID002/\r\n/pypi/log/ha01/ID001/\r\n")
                            .unwrap();
                        drop(data);
                        writer.write_all(b"226 Transfer complete\r\n").unwrap();
                    }
                } else if upper.starts_with("MLST ") {
                    let path = cmd[5..].trim();
                    if path.starts_with("file") {
                        writer
                            .write_all(b"250-Listing\r\n type=file;size=1; /x\r\n250 End\r\n")
                            .unwrap();
                    } else if path == "unsupported" {
                        writer.write_all(b"502 MLST not implemented\r\n").unwrap();
                    } else {
                        writer
                            .write_all(b"250-Listing\r\n type=dir; /pypi/log/ha01/ID001/\r\n250 End\r\n")
                            .unwrap();
                    }
                } else if upper == "QUIT" {
                    writer.write_all(b"221 Bye\r\n").unwrap();
                    break;
                } else {
                    writer.write_all(b"500 Unknown command\r\n").unwrap();
                }
            }
        });
        (addr, handle)
    }

    #[test]
    fn mock_ftp_session_roundtrip() {
        let (addr, handle) = spawn_mock_ftp();
        let mut ftp = FtpClient::connect_timeout(addr, Duration::from_secs(5)).unwrap();
        ftp.login("u", "p").unwrap();
        let entries = ftp.nlst(Some("/pypi/log/ha01")).unwrap();
        assert_eq!(
            entries,
            vec!["/pypi/log/ha01/ID002/", "/pypi/log/ha01/ID001/"]
        );
        // 目录事实行含 type=dir；文件不含；不支持的 MLST 返回 Err
        let dir_line = ftp.mlst(Some("/pypi/log/ha01/ID001/")).unwrap();
        assert!(dir_line.to_ascii_lowercase().contains("type=dir"));
        let file_line = ftp.mlst(Some("file.txt")).unwrap();
        assert!(!file_line.to_ascii_lowercase().contains("type=dir"));
        assert!(ftp.mlst(Some("unsupported")).is_err());
        // NLST 失败后控制连接仍同步，可继续下一次查询
        assert!(ftp.nlst(Some("/pypi/log/missing")).is_err());
        let entries = ftp.nlst(Some("/pypi/log/ha01")).unwrap();
        assert_eq!(entries.len(), 2);
        ftp.quit().unwrap();
        handle.join().unwrap();
    }
}
