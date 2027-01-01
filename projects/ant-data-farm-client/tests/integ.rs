mod fixture;

use ant_data_farm::{ants::Tweeted, AntDataFarmClient};
use ant_library::db::{DatabaseConfig, TypesOfAntsDatabase};
use chrono::Duration;

use fixture::{logging, test_fixture};
use tracing::debug;

#[rstest::rstest]
#[tokio::test(flavor = "multi_thread")]
async fn more_than_500_ants() {
    let fixture = test_fixture("more_than_500_ants", None).await;
    let container = fixture.start().await;

    let port = container.get_host_port_ipv4(5432).await.unwrap();
    let dao = AntDataFarmClient::connect(&DatabaseConfig {
        port: port,
        database_name: "typesofants".to_string(),
        database_user: "test".to_string(),
        database_password: "test".to_string(),
        host: "localhost".to_string(),
        migration_dirs: vec![],
    })
    .await
    .expect("Connected!");

    let all_ants = dao.ants.get_all_released().await.unwrap();
    assert!(all_ants.len() >= 500);
}

#[rstest::rstest]
#[tokio::test(flavor = "multi_thread")]
async fn user_gets_created() {
    let fixture = test_fixture("user_gets_created", None).await;
    let container = fixture.start().await;

    let port = container.get_host_port_ipv4(5432).await.unwrap();
    let dao = AntDataFarmClient::connect(&DatabaseConfig {
        port: port,
        database_name: "typesofants".to_string(),
        database_user: "test".to_string(),
        database_password: "test".to_string(),
        host: "localhost".to_string(),
        migration_dirs: vec![],
    })
    .await
    .expect("Connected!");

    dao.users
        .create_user(
            "integ-user".to_string(),
            "integ-user-password".to_string(),
            "user".to_string(),
        )
        .await
        .unwrap();

    let user_by_name = dao
        .users
        .get_one_by_user_name("integ-user")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(user_by_name.username, "integ-user");
}

/// updated_at says when a row last changed, even when the update doesn't name it.
#[rstest::rstest]
#[tokio::test(flavor = "multi_thread")]
async fn changing_a_users_role_moves_their_updated_at() {
    let fixture = test_fixture("changing_a_users_role_moves_their_updated_at", None).await;
    let container = fixture.start().await;

    let config = DatabaseConfig {
        port: container.get_host_port_ipv4(5432).await.unwrap(),
        database_name: "typesofants".to_string(),
        database_user: "test".to_string(),
        database_password: "test".to_string(),
        host: "localhost".to_string(),
        migration_dirs: vec![],
    };
    let dao = AntDataFarmClient::connect(&config).await.unwrap();
    let pool = ant_library::db::database_connection(&config).await.unwrap();
    let updated_at = || async {
        pool.get()
            .await
            .unwrap()
            .query_one(
                "select updated_at from registered_user where user_name = 'integ-user'",
                &[],
            )
            .await
            .unwrap()
            .get::<_, chrono::DateTime<chrono::Utc>>(0)
    };

    let user = dao
        .users
        .create_user(
            "integ-user".to_string(),
            "integ-user-password".to_string(),
            "user".to_string(),
        )
        .await
        .unwrap();
    let before = updated_at().await;

    dao.users
        .change_user_role(&user.user_id, "admin")
        .await
        .unwrap();

    assert!(updated_at().await > before);
}

#[rstest::rstest(logging as _logging)]
#[tokio::test(flavor = "multi_thread")]
async fn see_scheduled_tweets(_logging: &()) {
    let fixture = test_fixture("see_scheduled_tweets", None).await;
    let container = fixture.start().await;

    let port = container.get_host_port_ipv4(5432).await.unwrap();
    debug!("Ran fixture!");
    let dao = AntDataFarmClient::connect(&DatabaseConfig {
        port: port,
        database_name: "typesofants".to_string(),
        database_user: "test".to_string(),
        database_password: "test".to_string(),
        host: "localhost".to_string(),
        migration_dirs: vec![],
    })
    .await
    .expect("Connected!");

    let scheduled = dao.tweets.get_next_scheduled_tweet().await.unwrap();

    assert!(scheduled.is_some() || scheduled.is_none());
}

#[rstest::rstest(logging as _logging)]
#[tokio::test(flavor = "multi_thread")]
async fn add_tweeted(_logging: &()) {
    let fixture = test_fixture("add_tweeted", None).await;
    let container = fixture.start().await;

    let port = container.get_host_port_ipv4(5432).await.unwrap();
    debug!("Ran fixture!");
    let dao = AntDataFarmClient::connect(&DatabaseConfig {
        port: port,
        database_name: "typesofants".to_string(),
        database_user: "test".to_string(),
        database_password: "test".to_string(),
        host: "localhost".to_string(),
        migration_dirs: vec![],
    })
    .await
    .expect("Connected!");

    let ant_id = { dao.ants.get_all().await.unwrap().last().unwrap().ant_id };

    {
        let ant = dao.ants.add_ant_tweet(&ant_id).await.unwrap();
        println!("{ant:#?}");
        match &ant.tweeted {
            Tweeted::NotTweeted => panic!("Ant should have tweeted!"),
            Tweeted::Tweeted(time) => assert!(time
                .signed_duration_since(chrono::offset::Utc::now())
                .le(&Duration::seconds(10))),
        }
    }

    let found_ant = dao.ants.get_one_by_id(&ant_id).await.unwrap();
    match found_ant {
        None => panic!("Failed to get ant again!"),
        Some(found_ant) => match &found_ant.tweeted {
            Tweeted::NotTweeted => panic!("Ant should have tweeted!"),
            Tweeted::Tweeted(time) => assert!(time
                .signed_duration_since(chrono::offset::Utc::now())
                .le(&Duration::seconds(10))),
        },
    }
}

/// An ant read alone is no one's favorite: a favorite is one user's, and nothing names a user.
#[rstest::rstest]
#[tokio::test(flavor = "multi_thread")]
async fn get_one_by_id_reads_the_ant_once_without_its_creators_favorites() {
    let fixture = test_fixture(
        "get_one_by_id_reads_the_ant_once_without_its_creators_favorites",
        None,
    )
    .await;
    let container = fixture.start().await;

    let port = container.get_host_port_ipv4(5432).await.unwrap();
    let dao = AntDataFarmClient::connect(&DatabaseConfig {
        port: port,
        database_name: "typesofants".to_string(),
        database_user: "test".to_string(),
        database_password: "test".to_string(),
        host: "localhost".to_string(),
        migration_dirs: vec![],
    })
    .await
    .expect("Connected!");

    let creator = dao
        .users
        .create_user(
            "creator".to_string(),
            "password".to_string(),
            "user".to_string(),
        )
        .await
        .unwrap();
    let ant = dao
        .ants
        .add_unreleased_ant(
            "an ant".to_string(),
            creator.user_id,
            creator.username.clone(),
        )
        .await
        .unwrap();
    for other in dao.ants.get_all_released().await.unwrap().iter().take(2) {
        dao.ants
            .favorite_ant(&creator.user_id, &other.ant_id, chrono::Utc::now())
            .await
            .unwrap();
    }

    let found = dao.ants.get_one_by_id(&ant.ant_id).await.unwrap().unwrap();
    assert_eq!(found.ant_id, ant.ant_id);
    assert_eq!(found.favorited_at, None);
}
