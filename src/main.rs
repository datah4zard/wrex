use crate::app::App;

pub mod app;
pub mod event;
pub mod ui;

#[tokio::main]
async fn main() -> color_eyre::Result<()> {
    color_eyre::install()?;
    let terminal = ratatui::init();

    let mut app = App::new();
    for filename in std::env::args().skip(1) {
        app.open_file(filename.into(), false).await?;
    }

    let result = app.run(terminal).await;
    ratatui::restore();
    result
}
