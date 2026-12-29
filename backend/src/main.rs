use std::sync::{Arc, Mutex};

use actix_web::{get, web::Data, App, HttpResponse, HttpServer, Responder};
use bbk_server::{
    bgg_game::BGGGames, bgg_game_repository::BGGGameRepository, db::setup_db,
    meetup::events::get_events,
};

struct AppState {
    bgg_games: BGGGames,
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    let port = std::env::var("PORT")
        .expect("No port provided. Set one with env var PORT")
        .parse()
        .expect("Invalid port");

    let bgg_token = std::env::var("BGG_TOKEN").expect("No BGG_TOKEN provided");
    let bgg_game_list_username =
        std::env::var("BGG_GAME_LIST_USERNAME").expect("No BGG_GAME_LIST_USERNAME provided");

    let db = match std::env::var("DB_PATH") {
        Ok(path) => {
            println!("Using database at {}", path);
            rusqlite::Connection::open(path).expect("Could not open database")
        }
        Err(_) => {
            panic!("No database path provided. Set one with DB_PATH");
        }
    };

    setup_db(&db).expect("Could not setup database");

    let shared_db = Arc::new(Mutex::new(db));

    let app_state = Data::new(AppState {
        bgg_games: BGGGames::new(
            BGGGameRepository::new(shared_db),
            bgg_game_list_username,
            bgg_token,
        ),
    });

    // Keep the games cache in sync with BGG in the background
    app_state.bgg_games.start_sync_timer();

    println!("Starting server on port {}", port);

    HttpServer::new(move || {
        App::new()
            .app_data(app_state.clone())
            .service(events)
            .service(games)
    })
    .bind(("0.0.0.0", port))?
    .run()
    .await?;

    Ok(())
}

#[get("/events")]
async fn events() -> impl Responder {
    match get_events().await {
        Ok(evts) => HttpResponse::Ok().json(evts),
        Err(err) => {
            println!("Error: {}", err);
            HttpResponse::InternalServerError().finish()
        }
    }
}

#[get("/photos")]
async fn photos() -> impl Responder {
    HttpResponse::NotImplemented().finish()
}

#[get("/games")]
async fn games(app_state: Data<AppState>) -> impl Responder {
    match app_state.bgg_games.get_all() {
        Ok(games) => HttpResponse::Ok().json(games),
        Err(err) => {
            println!("Error: {}", err);
            HttpResponse::InternalServerError().finish()
        }
    }
}
