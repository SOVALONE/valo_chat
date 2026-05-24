use crossterm::{
    event::{self, Event, KeyCode},
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    ExecutableCommand,
};
use ratatui::{
    prelude::*,
    widgets::{Block, Borders, List, ListItem, Paragraph},
};
use std::io::{self, stdout};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_util::codec::{Framed, LinesCodec};
use futures_util::{SinkExt, StreamExt};

// --- КОНСТАНТА ВЕРСІЇ КЛІЄНТА ---
const CLIENT_VERSION: &str = "0.1.0"; 

struct App {
    messages: Vec<String>,
    input: String,
}

#[tokio::main]
async fn main() -> io::Result<()> {
    // 1. Підключаємося до сервера
    let server_addr = "127.0.0.1:8080";
    let stream = match TcpStream::connect(server_addr).await {
        Ok(s) => s,
        Err(_) => {
            eprintln!("Помилка: Не вдалося підключитися до сервера {}. Спочатку запусти server!", server_addr);
            return Ok(());
        }
    };

    // Створюємо асинхронний обгортковий потік для рядків
    let mut framed = Framed::new(stream, LinesCodec::new());

    // =================================================================
    // КРОК 1: РУКОСТИСКАННЯ ТА ПЕРЕВІРКА ВЕРСІЇ (ДЛЯ АВТООНОВЛЕННЯ)
    // =================================================================
    if framed.send(format!("VERSION:{}", CLIENT_VERSION)).await.is_err() {
        eprintln!("Помилка: Не вдалося відправити дані версії на сервер.");
        return Ok(());
    }

    // Чекаємо вердикт від сервера
    match framed.next().await {
        Some(Ok(response)) => {
            if response.starts_with("UPDATE_REQUIRED:") {
                let url = response.trim_start_matches("UPDATE_REQUIRED:");
                eprintln!("🚨 Ваша версія програми ({}) застаріла!", CLIENT_VERSION);
                eprintln!("Відкриваємо GitHub для завантаження оновлення: {}", url);
                
                if open::that(url).is_err() {
                    eprintln!("Не вдалося відкрити браузер автоматично. Перейдіть вручну: {}", url);
                }
                return Ok(());
            } else if response == "VERSION_OK" {
                println!("Версію підтверджено. Запуск чату...");
            } else {
                eprintln!("Сервер відхилив підключення: {}", response);
                return Ok(());
            }
        }
        _ => {
            eprintln!("Помилка: Сервер розірвав з'єднання під час перевірки версії.");
            return Ok(());
        }
    }

    // =================================================================
    // КРОК 2: ЗАПУСК ІНТЕРФЕЙСУ ЧАТУ
    // =================================================================
    let (mut sink, mut stream) = framed.split();

    // Створюємо канали зв'язку
    let (tx, mut rx) = mpsc::channel::<String>(100);
    let (tx_out, mut rx_out) = mpsc::channel::<String>(100);

    // Ініціалізація терміналу для Ratatui
    enable_raw_mode()?;
    stdout().execute(EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;

    // Стан нашого додатка
    let mut app = App {
        messages: vec![String::from("Система: Успішно підключено до сервера!")],
        input: String::new(),
    };

    // Фоновий таск для ПРИЙОМУ повідомлень від сервера
    tokio::spawn(async move {
        while let Some(Ok(line)) = stream.next().await {
            if tx.send(line).await.is_err() {
                break;
            }
        }
    });

    // Фоновий таск для ВІДПРАВКИ повідомлень на сервер
    tokio::spawn(async move {
        while let Some(msg) = rx_out.recv().await {
            if sink.send(msg).await.is_err() {
                break;
            }
        }
    });

    // Головний цикл програми
    loop {
        // Перевіряємо вхідні повідомлення з сервера
        while let Ok(msg) = rx.try_recv() {
            app.messages.push(msg);
        }

        // Рендеринг інтерфейсу
        terminal.draw(|frame| {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Min(1),    // Вікно чату
                    Constraint::Length(3), // Поле введення
                ])
                .split(frame.size());

            let items: Vec<ListItem> = app.messages
                .iter()
                .map(|msg| ListItem::new(msg.as_str()))
                .collect();
            
            let messages_list = List::new(items)
                .block(Block::default().borders(Borders::ALL).title(" Чат "));
            frame.render_widget(messages_list, chunks[0]);

            let input_box = Paragraph::new(app.input.as_str())
                .block(Block::default().borders(Borders::ALL).title(" Введіть повідомлення (Enter відправити, Esc вихід) "));
            frame.render_widget(input_box, chunks[1]);
        })?;

        // Обробка клавіатури без блокування потоку
        if event::poll(std::time::Duration::from_millis(16))? {
            if let Event::Key(key) = event::read()? {
                if key.kind == event::KeyEventKind::Press {
                    match key.code {
                        KeyCode::Esc => break, 
                        KeyCode::Enter => {
                            if !app.input.is_empty() {
                                let msg = app.input.clone();
                                app.messages.push(format!("Ти: {}", msg));
                                app.input.clear();

                                // Безпечно відправляємо в канал черги на відправку
                                let tx_out_clone = tx_out.clone();
                                tokio::spawn(async move {
                                    let _ = tx_out_clone.send(msg).await;
                                });
                            }
                        }
                        KeyCode::Char(c) => { app.input.push(c); }
                        KeyCode::Backspace => { app.input.pop(); }
                        _ => {}
                    }
                }
            }
        }
    }

    // Відновлення терміналу перед виходом
    disable_raw_mode()?;
    stdout().execute(LeaveAlternateScreen)?;
    Ok(())
}