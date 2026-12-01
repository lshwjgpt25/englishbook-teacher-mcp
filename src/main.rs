mod backend;
mod models;
mod tools;

use rmcp::{ServiceExt, transport::stdio};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let backend = backend::Backend::from_env()?;
    let service = tools::TeacherNotes::new(backend).serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
