//! AI 호출 전에 보여 줄 토큰 수와 금액 어림 (D-317, D-327) — 순수 함수.
//!
//! 토크나이저는 모델마다 다르고 우리는 어떤 모델이 붙을지 모른다. 그래서 하나의 수 대신 범위를 낸다.
//! 금액은 관리자가 적어 둔 단가로만 낸다. 단가나 쓰는 양을 모르면 `None` 이다 — 틀린 숫자를 내느니 비운다.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenRange {
    pub low: i64,
    pub high: i64,
}

/// 한글·한자·이모지는 글자당 0.5~1.5, 그 밖(라틴 글자·공백·문장부호)은 0.2~0.5 토큰으로 본다.
pub fn estimate_tokens(text: &str) -> TokenRange {
    let ascii = text.chars().filter(char::is_ascii).count() as i64;
    let wide = text.chars().count() as i64 - ascii;
    TokenRange { low: (wide * 5 + ascii * 2 + 9) / 10, high: (wide * 15 + ascii * 5 + 9) / 10 }
}

/// 모델 단가 — 토큰 100만 개당, 통화 단위의 백만분의 1. 둘 다 적혀 있을 때만 만들어진다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelPrice {
    pub in_micros: i64,
    pub out_micros: i64,
    pub currency: String,
}

impl ModelPrice {
    /// 저장된 칸에서. 하나라도 비었거나 음수면 단가를 모르는 것이다.
    pub fn from_columns(input: Option<i64>, output: Option<i64>, currency: &str) -> Option<Self> {
        match (input, output) {
            (Some(i), Some(o)) if i >= 0 && o >= 0 => Some(Self { in_micros: i, out_micros: o, currency: currency.trim().to_string() }),
            _ => None,
        }
    }
}

/// 한 작업이 모델을 부르는 수.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct CallPlan {
    pub min_calls: u32,
    pub max_calls: u32,
}

/// 예상 금액 — 통화 단위의 백만분의 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CostRange {
    pub low_micros: i64,
    pub high_micros: i64,
    pub currency: String,
}

/// 예상 금액의 범위. 낮은 값은 내리고 높은 값은 올린다.
///
/// `output` 이 `None` 이면 모델에 출력 상한을 보내지 않아 얼마나 쓸지 모르는 것이다 — 출력이 공짜일 때만 금액을 낸다.
pub fn estimate_cost(input: TokenRange, output: Option<TokenRange>, price: Option<&ModelPrice>) -> Option<CostRange> {
    let price = price?;
    let output = match output {
        Some(range) => range,
        None if price.out_micros == 0 => TokenRange { low: 0, high: 0 },
        None => return None,
    };
    let total = |i: i64, o: i64| i128::from(i) * i128::from(price.in_micros) + i128::from(o) * i128::from(price.out_micros);
    Some(CostRange {
        low_micros: i64::try_from(total(input.low, output.low) / 1_000_000).ok()?,
        high_micros: i64::try_from((total(input.high, output.high) + 999_999) / 1_000_000).ok()?,
        currency: price.currency.clone(),
    })
}

/// 두 금액을 더한다. 통화가 다르면 더할 수 없다 — 다만 0 은 어느 통화에도 더해진다.
pub fn add_cost(a: CostRange, b: CostRange) -> Option<CostRange> {
    if a.currency != b.currency {
        return if a.high_micros == 0 {
            Some(b)
        } else if b.high_micros == 0 {
            Some(a)
        } else {
            None
        };
    }
    Some(CostRange {
        low_micros: a.low_micros.checked_add(b.low_micros)?,
        high_micros: a.high_micros.checked_add(b.high_micros)?,
        currency: a.currency,
    })
}

impl CostRange {
    /// 화면에 보일 글자 `(낮은 값, 높은 값)`. 자릿수를 줄일 때도 낮은 값은 내리고 높은 값은 올려, 보인 범위가 계산한 범위를 품는다.
    pub fn text(&self) -> (String, String) {
        let currency = self.currency.to_ascii_uppercase();
        let whole_only = matches!(currency.as_str(), "KRW" | "JPY");
        // 센트에 못 미치는 낮은 값을 0.00 으로 적으면 공짜로 읽힌다 — 작은 값은 자릿수를 늘린다.
        let digits_for = |micros: i64| -> u32 {
            if whole_only {
                0
            } else if self.high_micros < 100_000 || (1..10_000).contains(&micros) {
                4
            } else {
                2
            }
        };
        let show = |micros: i64, up: bool| {
            let digits = digits_for(micros);
            let (unit, scale) = (10_i64.pow(6 - digits), 10_i64.pow(digits));
            let steps = micros / unit + i64::from(up && micros % unit != 0);
            let whole = group(steps / scale);
            let number = if digits == 0 { whole } else { format!("{whole}.{:0width$}", steps % scale, width = digits as usize) };
            match currency.as_str() {
                "USD" => format!("${number}"),
                "KRW" => format!("₩{number}"),
                "JPY" => format!("¥{number}"),
                "EUR" => format!("€{number}"),
                other => format!("{other} {number}"),
            }
        };
        (show(self.low_micros, false), show(self.high_micros, true))
    }
}

/// 천 단위 쉼표.
fn group(n: i64) -> String {
    let digits = n.to_string();
    let head = digits.len() % 3;
    let mut out = digits[..head].to_string();
    for (i, c) in digits[head..].chars().enumerate() {
        if i % 3 == 0 && !out.is_empty() {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// 단가 칸에 적을 수 있는 가장 큰 값(통화 단위).
const PRICE_MAX: i64 = 1_000_000;

/// 단가로 읽을 수 없는 글자.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadPrice;

/// 관리자가 적은 단가를 읽는다. 빈칸은 "모름"(`Ok(None)`), `0` 은 "공짜"다 — 둘을 섞지 않는다.
/// 부동소수를 거치지 않는다. 음수·지수 표기·쉼표·소수 7자리 이상은 받지 않는다.
pub fn parse_price(text: &str) -> Result<Option<i64>, BadPrice> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !plain(whole) || !plain(fraction) || whole.len() > 9 || fraction.len() > 6 {
        return Err(BadPrice);
    }
    let whole: i64 = whole.parse().map_err(|_| BadPrice)?;
    let fraction: i64 = format!("{fraction:0<6}").parse().map_err(|_| BadPrice)?;
    let micros = whole * 1_000_000 + fraction;
    if micros > PRICE_MAX * 1_000_000 { Err(BadPrice) } else { Ok(Some(micros)) }
}

/// 저장된 단가를 입력칸에 되돌려 쓴다. [`parse_price`] 로 다시 읽으면 같은 값이다.
pub fn price_text(micros: i64) -> String {
    let fraction = format!("{:06}", micros % 1_000_000);
    let fraction = fraction.trim_end_matches('0');
    let whole = micros / 1_000_000;
    if fraction.is_empty() { whole.to_string() } else { format!("{whole}.{fraction}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn price(i: i64, o: i64) -> ModelPrice {
        ModelPrice { in_micros: i, out_micros: o, currency: "USD".into() }
    }
    fn range(low: i64, high: i64) -> TokenRange {
        TokenRange { low, high }
    }
    fn usd(low: i64, high: i64) -> CostRange {
        CostRange { low_micros: low, high_micros: high, currency: "USD".into() }
    }

    #[test]
    fn cost_is_none_when_any_price_is_missing() {
        for (i, o) in [(None, None), (Some(3), None), (None, Some(15)), (Some(0), None), (None, Some(0)), (Some(-1), Some(3)), (Some(3), Some(-1))] {
            assert_eq!(ModelPrice::from_columns(i, o, "USD"), None, "{i:?} {o:?}");
        }
        assert_eq!(estimate_cost(range(1, 2), Some(range(1, 2)), None), None);
        // 출력 상한을 모르면 금액도 모른다.
        assert_eq!(estimate_cost(range(1, 2), None, Some(&price(3_000_000, 15_000_000))), None);
    }

    #[test]
    fn zero_price_is_zero_not_none() {
        let free = ModelPrice::from_columns(Some(0), Some(0), "USD").unwrap();
        assert_eq!(estimate_cost(range(5_000, 90_000), Some(range(0, 4_000)), Some(&free)), Some(usd(0, 0)));
        assert_eq!(estimate_cost(range(5_000, 90_000), None, Some(&free)), Some(usd(0, 0)), "출력이 공짜면 상한을 몰라도 0이다");
        // 입력만 값이 있으면 출력 상한을 몰라도 낼 수 있다.
        assert_eq!(estimate_cost(range(1_000_000, 2_000_000), None, Some(&price(3_000_000, 0))), Some(usd(3_000_000, 6_000_000)));
    }

    #[test]
    fn cost_is_an_ordered_range_that_only_grows() {
        // 6,300 × $3 + 1,200 × $15 = $0.0369, 20,160 × $3 + 3,500 × $15 = $0.11298 (백만 토큰당)
        assert_eq!(estimate_cost(range(6_300, 20_160), Some(range(1_200, 3_500)), Some(&price(3_000_000, 15_000_000))), Some(usd(36_900, 112_980)));
        let tokens = [0, 1, 999, 1_000_000, 987_654_321];
        let prices = [0, 1, 999_999, 1_000_000, 1_000_000_000_000];
        for low in tokens {
            for more in tokens {
                for (pi, po) in prices.iter().flat_map(|i| prices.iter().map(move |o| (*i, *o))) {
                    let p = price(pi, po);
                    let Some(c) = estimate_cost(range(low, low + more), Some(range(low, low + more)), Some(&p)) else { continue };
                    assert!(0 <= c.low_micros && c.low_micros <= c.high_micros, "{low}+{more} × {pi}/{po}");
                    if let Some(up) = estimate_cost(range(low + 1, low + more + 1), Some(range(low, low + more)), Some(&p)) {
                        assert!(c.low_micros <= up.low_micros && c.high_micros <= up.high_micros, "토큰이 늘었는데 금액이 줄었다");
                    }
                    // 하나라도 값이 있으면 0으로 보이지 않는다.
                    assert_eq!(c.high_micros == 0, (pi == 0 && po == 0) || low + more == 0);
                }
            }
        }
        // 넘치면 틀린 수 대신 비운다.
        assert_eq!(estimate_cost(range(i64::MAX, i64::MAX), Some(range(0, 0)), Some(&price(1_000_000_000_000, 0))), None);
    }

    #[test]
    fn costs_in_different_currencies_are_not_added() {
        let won = |l, h| CostRange { low_micros: l, high_micros: h, currency: "KRW".into() };
        assert_eq!(add_cost(usd(1, 2), usd(3, 4)), Some(usd(4, 6)));
        assert_eq!(add_cost(usd(1, 2), won(3, 4)), None);
        assert_eq!(add_cost(usd(0, 0), won(3, 4)), Some(won(3, 4)));
        assert_eq!(add_cost(won(3, 4), usd(0, 0)), Some(won(3, 4)));
        assert_eq!(add_cost(usd(1, i64::MAX), usd(1, 1)), None);
    }

    #[test]
    fn shown_amount_contains_the_computed_range() {
        let show = |c: CostRange| { let (a, b) = c.text(); format!("{a} ~ {b}") };
        assert_eq!(show(usd(36_900, 112_980)), "$0.03 ~ $0.12");
        assert_eq!(show(usd(1_234_560_000, 1_234_560_001)), "$1,234.56 ~ $1,234.57");
        // 아주 작은 금액이 $0.00 으로 보이지 않는다.
        assert_eq!(show(usd(0, 1)), "$0.0000 ~ $0.0001");
        assert_eq!(show(usd(1_250, 99_999)), "$0.0012 ~ $0.1000");
        // 낮은 값만 센트에 못 미칠 때.
        assert_eq!([(1_479, 310_000), (9_999, 310_000), (10_000, 310_000), (0, 310_000)].map(|(l, h)| show(usd(l, h))),
            ["$0.0014 ~ $0.31", "$0.0099 ~ $0.31", "$0.01 ~ $0.31", "$0.00 ~ $0.31"]);
        assert_eq!(show(CostRange { low_micros: 1_900_000, high_micros: 1_234_000_001, currency: "KRW".into() }), "₩1 ~ ₩1,235");
        assert_eq!(show(CostRange { low_micros: 1_000_000, high_micros: 2_000_000, currency: "chf".into() }), "CHF 1.00 ~ CHF 2.00");
        assert_eq!([0, 12, 999, 1_000, 123_456, 1_234_567].map(group), ["0", "12", "999", "1,000", "123,456", "1,234,567"]);
    }

    #[test]
    fn typed_price_is_read_exactly_or_refused() {
        assert_eq!(parse_price(""), Ok(None));
        assert_eq!(parse_price("  "), Ok(None));
        for (text, micros) in [("0", 0), ("0.0", 0), ("3", 3_000_000), (" 0.15 ", 150_000), ("0.000001", 1), ("0.075", 75_000), ("1000000", 1_000_000_000_000)] {
            assert_eq!(parse_price(text), Ok(Some(micros)), "{text}");
        }
        for bad in ["-1", "+1", "1e3", "1,000", "1.", ".5", ".", "1.2.3", "0.0000001", "1000000.000001", "9999999999", "공짜", "$3", "1 000", "NaN"] {
            assert_eq!(parse_price(bad), Err(BadPrice), "{bad}");
        }
        for micros in [0, 1, 10, 75_000, 150_000, 999_999, 1_000_000, 2_500_000, 1_000_000_000_000] {
            assert_eq!(parse_price(&price_text(micros)), Ok(Some(micros)), "{micros}");
        }
    }

    #[test]
    fn estimate_is_an_ordered_range_that_only_grows() {
        assert_eq!(estimate_tokens(""), TokenRange { low: 0, high: 0 });
        assert_eq!(estimate_tokens("가"), TokenRange { low: 1, high: 2 });
        assert_eq!(estimate_tokens(&"가".repeat(1000)), TokenRange { low: 500, high: 1500 });
        assert_eq!(estimate_tokens(&"word ".repeat(200)), TokenRange { low: 200, high: 500 });
        // 어떤 글을 이어 붙여도 순서가 뒤집히거나 줄지 않는다.
        let pieces = ["가나다", "hello, world", "『漢字』", "\n\n", "👩‍👩‍👧", "é", "123"];
        for a in pieces {
            for b in pieces {
                for n in [1, 7, 300] {
                    let one = estimate_tokens(&a.repeat(n));
                    let both = estimate_tokens(&(a.repeat(n) + b));
                    assert!(0 < one.low && one.low <= one.high, "{a:?}×{n}");
                    assert!(one.low <= both.low && one.high <= both.high, "{a:?}×{n} + {b:?}");
                }
            }
        }
    }
}
