// One CLI process per turn. The parent deadline covers stdin, venue locking,
// socket connect, backpressure and all unrelated messages together.
use super::*;
use std::io::{BufRead, BufReader};
use std::sync::mpsc;
use std::thread;

pub(super) const MAX_LINE: usize = 262144;
const MAX_TRAFFIC: usize = 4 * 1024 * 1024;

pub(super) fn valid_request(q: &Value) -> bool {
    q["jsonrpc"] == "2.0"
        && (q["id"].is_string() || q["id"].is_i64() || q["id"].is_u64())
        && q["method"].as_str().is_some_and(|m| !m.is_empty())
        && q.get("params").is_none_or(|v| v.is_object() || v.is_array())
        && q.get("result").is_none()
        && q.get("error").is_none()
}

fn line(input: &mut impl BufRead, request: bool) -> Result<(Value, usize)> {
    let mut raw = Vec::new();
    let n = Read::by_ref(input).take((MAX_LINE + 1) as u64).read_until(b'\n', &mut raw)?;
    ensure(n > 0 && n <= MAX_LINE && (request || raw.ends_with(b"\n")), "invalid RPC frame")?;
    let value = serde_json::from_slice(&raw).map_err(|_| io::Error::other("invalid RPC JSON"))?;
    Ok((value, n))
}

fn response(input: &mut impl BufRead, id: &Value) -> Result<Value> {
    let mut total = 0;
    for _ in 0..1024 {
        let (v, n) = line(input, false)?;
        total += n;
        ensure(total <= MAX_TRAFFIC && v.is_object(), "RPC response limit or format")?;
        if v.get("id") != Some(id) || v.get("method").is_some() {
            continue;
        }
        ensure(v["jsonrpc"] == "2.0" && (v.get("result").is_some() ^ v.get("error").is_some()),
               "invalid matching response")?;
        if let Some(e) = v.get("error") {
            ensure(e["code"].is_i64() && e["message"].is_string(), "invalid RPC error")?;
        }
        return Ok(v);
    }
    Err(io::Error::other("too many unrelated RPC frames"))
}

fn turn(name: &str, inc: &str) -> Result<Value> {
    let (q, _) = line(&mut io::stdin().lock(), true)?;
    ensure(valid_request(&q), "expected JSON-RPC request with id")?;
    let mut bytes = serde_json::to_vec(&q).map_err(io::Error::other)?;
    bytes.push(b'\n');
    ensure(bytes.len() <= MAX_LINE, "request too large")?;
    let socket = persistent::rpc_socket(name, inc)?;
    let mut stream = pomar_local::dial(&socket, pomar_local::effective_uid()).map_err(io::Error::other)?;
    stream.write_all(&bytes)?;
    response(&mut BufReader::new(stream), &q["id"])
}

fn bounded<F: FnOnce() -> Result<Value> + Send + 'static>(duration: Duration, work: F) -> Result<Value> {
    let (send, receive) = mpsc::sync_channel(1);
    thread::Builder::new().spawn(move || { let _ = send.send(work()); })?;
    receive.recv_timeout(duration).map_err(|_| io::Error::other("RPC deadline or interruption, outcome unknown"))?
}

pub(super) fn run(name: &str, args: &[&str]) -> Result {
    let (inc, ms) = match args {
        ["--incarnation", i] => (*i, 30000),
        ["--incarnation", i, "--timeout-ms", t] => (*i, t.parse::<u64>().map_err(io::Error::other)?),
        _ => return Err(io::Error::other("expected --incarnation ID [--timeout-ms N]")),
    };
    ensure(valid(inc) && (1..=120000).contains(&ms), "invalid RPC incarnation or deadline")?;
    let (name, inc) = (name.to_owned(), inc.to_owned());
    let result = bounded(Duration::from_millis(ms), move || turn(&name, &inc))?;
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn correlation() {
        let mut data = &br#"{"jsonrpc":"2.0","method":"progress"}
{"jsonrpc":"2.0","id":"1","result":false}
{"jsonrpc":"2.0","id":1,"result":null}
"#[..];
        assert!(response(&mut data, &json!(1)).unwrap()["result"].is_null());
        assert!(response(&mut data, &json!(1)).is_err());
    }
    #[test]
    fn rejects_invalid_matching_responses() {
        for frame in [
            br#"{"jsonrpc":"1.0","id":7,"result":true}
"#.as_slice(),
            br#"{"jsonrpc":"2.0","id":7,"result":true,"error":{"code":1,"message":"bad"}}
"#.as_slice(),
            br#"{"jsonrpc":"2.0","id":7,"error":{"code":"1","message":"bad"}}
"#.as_slice(),
            br#"{"jsonrpc":"2.0","id":7,"result":true}"#.as_slice(),
        ] {
            assert!(response(&mut &frame[..], &json!(7)).is_err());
        }
    }

    #[test]
    fn rejects_excess_unrelated_response_frames() {
        let unrelated = b"{\"jsonrpc\":\"2.0\",\"id\":8,\"result\":true}\n";
        let mut data = unrelated.repeat(1024);
        data.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":true}\n");
        assert!(response(&mut &data[..], &json!(7)).is_err());
    }

    #[test]
    fn limits() {
        assert!(!valid_request(&json!({"method":"x","jsonrpc":"2.0"})));
        assert!(valid_request(&json!({"method":"x","jsonrpc":"2.0","id":0})));
        assert!(response(&mut &vec![b'x'; MAX_LINE+1][..], &json!(0)).is_err());
        assert!(bounded(Duration::from_millis(5), || {
            thread::sleep(Duration::from_millis(100));
            Ok(Value::Null)
        }).is_err());
    }
}
