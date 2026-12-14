//! Vagrantfile 해석기. 강의 저장소에 있는 Vagrantfile이 사용하는 Ruby 문법만 다룬다.
//! 결과는 tools/oracle.rb(실제 Ruby로 실행한 결과)와 같아야 하고 tests/fixtures.rs가 이를 확인한다.

mod eval;
mod lexer;
mod parser;

/// 구문 트리. Vagrantfile을 k8slabfile로 옮길 때(`lab::convert`) 사용한다
pub(crate) use parser::{Block, Expr, Stmt, StrSeg};

use serde_json::Value;

/// Ruby처럼 맨 앞의 BOM을 건너뛰고 CRLF 줄바꿈을 LF로 읽는다. Windows의 git은 CRLF로 받을 수 있다.
pub(crate) fn normalize(src: &str) -> String {
    src.strip_prefix('\u{feff}')
        .unwrap_or(src)
        .replace("\r\n", "\n")
}

/// Vagrantfile 내용을 구문 트리로 읽는다. 줄 번호는 1부터 센다
pub(crate) fn ast(src: &str) -> Result<Vec<Stmt>, String> {
    let tokens = lexer::lex(&normalize(src)).map_err(|e| format!("failed to tokenize: {e}"))?;
    parser::parse(tokens).map_err(|e| format!("failed to parse: {e}"))
}

/// Vagrantfile 내용을 읽어 실행 계획(JSON)을 만든다. `arch`는 `uname -m` 결과(arm64 또는 x86_64)다.
pub fn plan(src: &str, arch: &str) -> Result<Value, String> {
    let prog = ast(src)?;
    eval::Evaluator::new(arch)
        .run(&prog)
        .map_err(|e| format!("failed to evaluate: {e}"))
}

/// 이 컴퓨터에서 `uname -m`이 돌려줄 값. Windows는 uname이 없지만 같은 기준으로 맞춘다.
pub fn host_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => other,
    }
}
