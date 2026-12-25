use crate::{
    config::{integer, name},
    model::{Kind, Power, Reading},
};
use serde_json::Value;
use std::{
    net::{ToSocketAddrs, UdpSocket},
    time::{Duration, Instant},
};

// PowerNet MIB. The common prefix encodes 1.3.6.1.4.1.318.1.1.1.
const PREFIX: &[u8] = &[43, 6, 1, 4, 1, 0x82, 62, 1, 1, 1];
const OIDS: [[u8; 4]; 5] = [
    [2, 2, 1, 0],
    [2, 2, 3, 0],
    [4, 1, 1, 0],
    [4, 2, 3, 0],
    [2, 2, 4, 0],
];

fn wrap(tag: u8, data: &[u8]) -> Vec<u8> {
    let len = data.len();
    let mut bytes = match len {
        0..=127 => vec![tag, len as u8],
        128..=255 => vec![tag, 129, len as u8],
        _ => vec![tag, 130, (len >> 8) as u8, len as u8],
    };
    bytes.extend_from_slice(data);
    bytes
}
fn number(v: u32) -> Vec<u8> {
    let b = v.to_be_bytes();
    let mut i = 0;
    while i < 3 && b[i] == 0 && b[i + 1] < 128 {
        i += 1;
    }
    wrap(2, &b[i..])
}
fn request(id: u32, community: &[u8], fields: &[usize]) -> Vec<u8> {
    let mut bindings = Vec::new();
    for &i in fields {
        let oid = wrap(6, &[PREFIX, &OIDS[i]].concat());
        bindings.extend(wrap(0x30, &[oid, wrap(5, &[])].concat()));
    }
    let get = wrap(
        0xa0,
        &[number(id), number(0), number(0), wrap(0x30, &bindings)].concat(),
    );
    wrap(0x30, &[number(0), wrap(4, community), get].concat())
}

struct Cursor<'a>(&'a [u8]);
impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (part, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(part)
    }
    fn field(&mut self) -> Option<(u8, &'a [u8])> {
        let tag = self.take(1)?[0];
        let len = match self.take(1)?[0] {
            n @ 0..=127 => n as usize,
            n @ 0x81..=0x84 => self
                .take((n & 0x7f) as usize)?
                .iter()
                .fold(0usize, |len, &b| (len << 8) | b as usize),
            _ => return None,
        };
        Some((tag, self.take(len)?))
    }
    fn expect(&mut self, tag: u8) -> Option<Cursor<'a>> {
        let (actual, b) = self.field()?;
        (tag == actual).then_some(Cursor(b))
    }
    fn int(&mut self) -> Option<u32> {
        decode(2, self.expect(2)?.0)
    }
}
fn decode(tag: u8, raw: &[u8]) -> Option<u32> {
    if !matches!(tag, 2 | 0x41..=0x43)
        || raw.is_empty()
        || raw.len() > 5
        || (tag == 2 && raw[0] >= 128)
    {
        return None;
    }
    raw.iter()
        .try_fold(0u32, |n, &b| n.checked_mul(256)?.checked_add(b.into()))
}
#[derive(Debug, PartialEq)]
enum Reply {
    Drop(usize),
    Error(u32),
    Data([Option<u32>; 5]),
}

fn parse(bytes: &[u8], id: u32, community: &[u8], fields: &[usize]) -> Option<Reply> {
    let mut packet = Cursor(bytes);
    let mut message = packet.expect(0x30)?;
    if !packet.0.is_empty() || message.int()? != 0 || message.expect(4)?.0 != community {
        return None;
    }
    let mut pdu = message.expect(0xa2)?;
    if !message.0.is_empty() || pdu.int()? != id {
        return None;
    }
    let (error, index) = (pdu.int()?, pdu.int()? as usize);
    let mut list = pdu.expect(0x30)?;
    if !pdu.0.is_empty() {
        return None;
    }
    if error == 2 && (1..=fields.len()).contains(&index) {
        return Some(Reply::Drop(index - 1));
    }
    if error != 0 {
        return Some(Reply::Error(error));
    }
    if index != 0 {
        return None;
    }
    let mut values = [None; 5];
    let mut seen = [false; 5];
    while !list.0.is_empty() {
        let mut binding = list.expect(0x30)?;
        let oid = binding.expect(6)?.0;
        let (tag, raw) = binding.field()?;
        if !binding.0.is_empty() {
            return None;
        }
        if let Some(tail) = oid.strip_prefix(PREFIX)
            && let Some(&i) = fields.iter().find(|&&i| OIDS[i] == tail)
        {
            if seen[i] {
                return None;
            }
            seen[i] = true;
            values[i] = decode(tag, raw);
        }
    }
    seen.contains(&true).then_some(Reply::Data(values))
}

pub fn reading(values: [Option<u32>; 5]) -> Option<Reading> {
    let [charge, ticks, status, load, replace] = values;
    let charge = charge.filter(|n| *n <= 100).map(f64::from);
    let status = status.filter(|n| (2..=17).contains(n));
    let minutes = ticks.filter(|n| *n <= 36_000_000).map(|t| t as f64 / 6000.);
    let replace = replace.filter(|v| matches!(v, 1 | 2)).map(|v| v == 2);
    let mut row = Reading::new(Kind::Ups, "", charge);
    let mode = match status {
        Some(2) => "от сети",
        Some(3) => "от батареи",
        Some(4) => "от сети, AVR повышает напряжение",
        Some(12) => "от сети, AVR понижает напряжение",
        Some(6) => "программный байпас",
        Some(9) => "переключён на байпас",
        Some(10) => "байпас из-за отказа оборудования",
        Some(16) => "аварийный статический байпас",
        Some(17) => "резерв статического байпаса",
        Some(7) => "выход выключен",
        Some(8) => "перезагрузка",
        Some(13) => "эко-режим",
        Some(14) => "горячий резерв",
        Some(15) => "тест батареи",
        Some(5) => "спящий режим по таймеру",
        Some(11) => "сон до восстановления питания",
        _ => "режим неизвестен",
    };
    row.detail = format!(
        "{mode} · {}",
        charge
            .map(|c| format!("{c}%"))
            .unwrap_or_else(|| "заряд неизвестен".into())
    );
    if let Some(t) = ticks.filter(|_| minutes.is_some()) {
        row.facts.push(("осталось мин", t as f64 / 6000.));
        row.detail
            .push_str(&format!(" · {} мин {:02} с", t / 6000, t / 100 % 60));
    }
    if let Some(l) = load.filter(|n| *n <= 200) {
        row.facts.push(("нагрузка %", l as f64));
        row.detail.push_str(&format!(" · нагрузка {l}%"));
    }
    if replace == Some(true) {
        row.detail.push_str(" · заменить батарею");
    }
    if let Some(status) = status {
        row.facts.push(("режим", status as f64));
    }
    if let Some(replace) = replace {
        row.facts.push(("замена батареи", f64::from(replace)));
    }
    row.power = Some(Power {
        battery: match status {
            Some(3) => Some(true),
            Some(2 | 4 | 6 | 9 | 10 | 12..=17) => Some(false),
            _ => None,
        },
        bypass: status.map(|v| matches!(v, 6 | 9 | 10 | 16 | 17)),
        degraded: matches!(status, Some(4 | 6..=10 | 12 | 13 | 16 | 17)),
        replace,
        minutes,
    });
    Some(row)
}

pub struct UpsReader {
    fields: Vec<usize>,
    id: u32,
    pub note: String,
}
impl UpsReader {
    pub fn new() -> Self {
        Self {
            fields: (0..5).collect(),
            id: 1,
            note: String::new(),
        }
    }
    pub fn poll(&mut self, cfg: &Value, reset: bool) -> Option<Reading> {
        if reset || self.fields.is_empty() {
            self.fields = (0..5).collect();
        }
        let host = name(&cfg["Host"]).unwrap_or("127.0.0.1");
        let port = integer(&cfg["Port"], 1, 65535, 161) as u16;
        let community = cfg["Community"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("public")
            .as_bytes();
        self.note = format!("Нет ответа от SNMP-агента {host}:{port}");
        if community.len() > 4096 {
            return None;
        }
        let timeout = Duration::from_millis(integer(&cfg["TimeoutMs"], 200, 30000, 1500));
        let address = (host, port).to_socket_addrs().ok()?.next()?;
        let socket = UdpSocket::bind(if address.is_ipv6() {
            "[::]:0"
        } else {
            "0.0.0.0:0"
        })
        .ok()?;
        socket.connect(address).ok()?;
        socket.set_write_timeout(Some(timeout)).ok()?;
        let mut bytes = [0u8; 8192];
        while !self.fields.is_empty() {
            self.id = self.id % 0x7fff_fffe + 1;
            socket
                .send(&request(self.id, community, &self.fields))
                .ok()?;
            let start = Instant::now();
            loop {
                socket
                    .set_read_timeout(Some(timeout.checked_sub(start.elapsed())?))
                    .ok()?;
                let n = match socket.recv(&mut bytes) {
                    Ok(n) => n,
                    Err(err) => {
                        let why = match err.kind() {
                            std::io::ErrorKind::ConnectionReset => {
                                "Порт закрыт, проверьте службу SNMP"
                            }
                            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
                                "Истекло время ожидания SNMP"
                            }
                            _ => "Ошибка получения SNMP",
                        };
                        self.note = format!("{why} · {host}:{port} · {err}");
                        return None;
                    }
                };
                match parse(&bytes[..n], self.id, community, &self.fields) {
                    Some(Reply::Error(code)) => {
                        self.note = format!("Ошибка SNMP · код {code}");
                        return None;
                    }
                    Some(Reply::Data(values)) => {
                        self.note = format!("SNMP-агент отвечает · {host}:{port}");
                        for (i, (field, min, max)) in [
                            ("заряд", 0, 100),
                            ("остаток времени", 0, 36_000_000),
                            ("режим питания", 2, 17),
                            ("нагрузка", 0, 200),
                            ("замена батареи", 1, 2),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let why = if !self.fields.contains(&i) {
                                "не поддерживается"
                            } else if let Some(v) = values[i] {
                                if (min..=max).contains(&v) {
                                    continue;
                                }
                                "значение вне диапазона"
                            } else {
                                "значение отсутствует или неизвестный тип"
                            };
                            self.note.push_str(&format!("\r\n  {field} · {why}"));
                        }
                        let mut row = reading(values)?;
                        if !self.fields.contains(&0) {
                            row.detail
                                .push_str(" · агент не поддерживает чтение заряда");
                        }
                        return Some(row);
                    }
                    Some(Reply::Drop(i)) => {
                        if self.fields.len() == 1 {
                            self.note = "Агент не отдал ни одного из запрошенных значений".into();
                            return None;
                        }
                        self.fields.remove(i);
                        break;
                    }
                    None => continue,
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_ber_and_request_identity() {
        let oid = wrap(6, &[PREFIX, &OIDS[0]].concat());
        let binding = wrap(0x30, &[oid, number(99)].concat());
        let make = |items: &[u8], err, index| {
            let pdu = wrap(
                0xa2,
                &[number(128), number(err), number(index), wrap(0x30, items)].concat(),
            );
            wrap(0x30, &[number(0), wrap(4, b"test"), pdu].concat())
        };
        let packet = make(&binding, 0, 0);
        let read = |b: &[u8]| parse(b, 128, b"test", &[0, 1]);
        assert_eq!(
            read(&packet),
            Some(Reply::Data([Some(99), None, None, None, None]))
        );
        for n in 0..packet.len() {
            assert_eq!(read(&packet[..n]), None);
        }
        assert_eq!(parse(&packet, 127, b"test", &[0]), None);
        assert_eq!(parse(&packet, 128, b"other", &[0]), None);
        assert_eq!(read(&make(&binding.repeat(2), 0, 0)), None);
        assert_eq!(read(&make(&[], 2, 2)), Some(Reply::Drop(1)));
        assert_eq!(read(&make(&[], 5, 1)), Some(Reply::Error(5)));
        for len in [3, 4] {
            let mut long = vec![0x30, 0x80 | len];
            long.resize(1 + len as usize, 0);
            long.extend_from_slice(&packet[1..]);
            assert_eq!(read(&long), read(&packet));
            long[2] = 255;
            assert_eq!(read(&long), None);
        }
        assert_eq!(read(&make(&[], 2, 0)), Some(Reply::Error(2)));
        assert_eq!(read(&make(&[], 2, 3)), Some(Reply::Error(2)));
        assert_eq!(read(&make(&[0x30, 0x82, 255, 255], 0, 0)), None);
    }
}
