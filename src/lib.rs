//! k8slab 라이브러리. 실행 파일(src/main.rs)과 시험(tests/)이 함께 사용한다.

pub mod boxes;
pub mod default_lab;
pub mod guest;
pub mod lab;
pub mod manage;
pub mod progress;
pub mod ssh;
pub mod sshcmd;
pub mod state;
#[cfg(test)]
mod testutil;
pub mod up;
pub mod vagrantfile;
pub mod vbox;
