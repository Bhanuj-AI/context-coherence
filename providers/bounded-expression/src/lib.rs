//! Independent bounded language implementation. No core, Python, Wasm or OS I/O.
//! The only resource operation is broker.read. Untrusted programs are parsed as
//! data, never evaluated as host code. Every executed read is broker-delivered.
use co2_provider_spi::*;
use std::sync::Arc;
pub struct BoundedExpressionProvider;
pub fn profile() -> ExecutionProfileV1 {
    ExecutionProfileV1 {
        id: "bounded-expression/1".into(),
        version: "expr1.0;nodes256;depth32;i64-checked".into(),
        boundary: "closed-expression-language;broker-only-inputs;no-host-code".into(),
        max_workload_bytes: 4096,
        max_input_bytes: 32,
        max_output_bytes: 20,
    }
}
fn err(message: &str) -> ProviderError {
    ProviderError(message.into())
}
#[derive(Debug)]
enum Expr {
    Const(i64),
    Read(usize),
    Add(Box<Expr>, Box<Expr>),
    Mul(Box<Expr>, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
}
struct Parser {
    tokens: Vec<String>,
    position: usize,
    nodes: usize,
}
impl Parser {
    fn token(&mut self) -> Result<String, ProviderError> {
        let token = self
            .tokens
            .get(self.position)
            .ok_or(err("incomplete expression"))?
            .clone();
        self.position += 1;
        Ok(token)
    }
    fn expr(&mut self, depth: usize) -> Result<Expr, ProviderError> {
        self.nodes += 1;
        if depth > 32 || self.nodes > 256 {
            return Err(err("expression depth/node limit"));
        }
        if self.token()? != "(" {
            return Err(err("expected opening parenthesis"));
        }
        let op = self.token()?;
        let value = match op.as_str() {
            "const" => Expr::Const(
                self.token()?
                    .parse()
                    .map_err(|_| err("invalid i64 constant"))?,
            ),
            "read" => Expr::Read(
                self.token()?
                    .parse()
                    .map_err(|_| err("invalid resource handle"))?,
            ),
            "add" => Expr::Add(
                Box::new(self.expr(depth + 1)?),
                Box::new(self.expr(depth + 1)?),
            ),
            "mul" => Expr::Mul(
                Box::new(self.expr(depth + 1)?),
                Box::new(self.expr(depth + 1)?),
            ),
            "if-positive" => Expr::If(
                Box::new(self.expr(depth + 1)?),
                Box::new(self.expr(depth + 1)?),
                Box::new(self.expr(depth + 1)?),
            ),
            _ => return Err(err("unsupported language operation")),
        };
        if self.token()? != ")" {
            return Err(err("expected closing parenthesis"));
        }
        Ok(value)
    }
}
fn parse(bytes: &[u8]) -> Result<Expr, ProviderError> {
    if bytes.len() > 4096 {
        return Err(err("expression workload limit"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| err("workload must be UTF-8"))?;
    let tokens = text
        .replace('(', " ( ")
        .replace(')', " ) ")
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if tokens.len() > 1280 {
        return Err(err("token limit"));
    }
    let mut parser = Parser {
        tokens,
        position: 0,
        nodes: 0,
    };
    let ast = parser.expr(1)?;
    if parser.position != parser.tokens.len() {
        return Err(err("trailing workload tokens"));
    }
    Ok(ast)
}
fn evaluate(expr: &Expr, broker: &dyn DependencyBrokerV1) -> Result<i64, ProviderError> {
    match expr {
        Expr::Const(v) => Ok(*v),
        Expr::Read(handle) => {
            let bytes = broker.read(*handle, "evaluate")?;
            if bytes.len() > 32 {
                return Err(err("input length limit"));
            }
            std::str::from_utf8(&bytes)
                .map_err(|_| err("input encoding"))?
                .parse()
                .map_err(|_| err("input must be decimal i64"))
        }
        Expr::Add(a, b) => evaluate(a, broker)?
            .checked_add(evaluate(b, broker)?)
            .ok_or(err("arithmetic overflow")),
        Expr::Mul(a, b) => evaluate(a, broker)?
            .checked_mul(evaluate(b, broker)?)
            .ok_or(err("arithmetic overflow")),
        Expr::If(c, a, b) => {
            if evaluate(c, broker)? > 0 {
                evaluate(a, broker)
            } else {
                evaluate(b, broker)
            }
        }
    }
}
impl RuntimeEnforcementProviderV1 for BoundedExpressionProvider {
    fn identity(&self) -> ProviderIdentityV1 {
        ProviderIdentityV1 {
            implementation: "co2.bounded-expression".into(),
            version: "1.0.0".into(),
            spi: SPI_VERSION,
        }
    }
    fn profiles(&self) -> Result<Vec<ExecutionProfileV1>, ProviderError> {
        Ok(vec![profile()])
    }
    fn validate(&self, p: &ExecutionProfileV1, workload: &[u8]) -> Result<(), ProviderError> {
        if *p != profile() {
            return Err(err("unsupported expression profile"));
        }
        parse(workload)?;
        Ok(())
    }
    fn execute(
        &self,
        intent: &ExecutionIntentV1,
        broker: Arc<dyn DependencyBrokerV1>,
    ) -> Result<ExecutionOutputV1, ProviderError> {
        if intent.spi != SPI_VERSION || intent.provider != self.identity() {
            return Err(err("intent/provider version mismatch"));
        }
        self.validate(&intent.profile, &intent.workload)?;
        Ok(ExecutionOutputV1 {
            value: evaluate(&parse(&intent.workload)?, broker.as_ref())?
                .to_string()
                .into_bytes(),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Broker;
    impl DependencyBrokerV1 for Broker {
        fn read(&self, h: usize, _: &str) -> Result<Vec<u8>, ProviderError> {
            match h {
                0 => Ok(b"7".to_vec()),
                1 => Ok(b"4".to_vec()),
                _ => Err(err("undeclared")),
            }
        }
    }
    #[test]
    fn actual_parser_and_evaluator_use_broker_values() {
        assert_eq!(
            evaluate(
                &parse(b"(add (read 0) (mul (const 2) (read 1)))").unwrap(),
                &Broker
            )
            .unwrap(),
            15
        );
    }
    #[test]
    fn denied_ambient_operations_and_trailing_data() {
        for text in [
            "(env HOME)",
            "(network example)",
            "(read 0) (const 9)",
            "(read -1)",
        ] {
            assert!(parse(text.as_bytes()).is_err());
        }
    }
    #[test]
    fn branch_does_not_read_untaken_resource() {
        assert_eq!(
            evaluate(
                &parse(b"(if-positive (const 1) (read 0) (read 999))").unwrap(),
                &Broker
            )
            .unwrap(),
            7
        );
    }
    #[test]
    fn overflow_and_depth_are_failures() {
        assert!(
            evaluate(
                &parse(b"(add (const 9223372036854775807) (const 1))").unwrap(),
                &Broker
            )
            .is_err()
        );
        let deep = format!(
            "{}(const 1){}",
            "(add (const 1) ".repeat(33),
            ")".repeat(33)
        );
        assert!(parse(deep.as_bytes()).is_err());
    }
}
