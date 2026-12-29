use std::{
    env::set_var,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use ant_data_farm::AntDataFarmClient;
use ant_library::{
    clock::TestClock, db::TypesOfAntsDatabase, metrics::Telemetry, rng::TestSeededRng,
    sd::reader::ServiceDiscovery,
};
use ant_library_test::{
    axum_test_client::TestClient, consul_fixture::ConsulFixture, db::TestDatabase,
};
use ant_on_the_web::{
    make_routes,
    metrics::Metrics,
    released_ants::ReleasedAnts,
    sms::{SmsError, SmsSender},
    state::InnerApiState,
    users::{
        AddEmailRequest, AddEmailResponse, AddPhoneNumberRequest, AddPhoneNumberResponse,
        AddResolution, GetUserResponse, LoginMethod, LoginRequest, LoginResponse, SignupRequest,
        VerificationAttemptRequest, VerificationSubmission,
    },
    x_ant::{XAntNames, X_ANT_NAMES},
    ApiOptions,
};
use http::{header::SET_COOKIE, HeaderMap, StatusCode};
use serde_json::json;
use serde_json_assert::assert_json_eq;

use crate::fixture_github::TestGithubStats;
use crate::fixture_sms::first_otp;
use crate::{fixture_email::TestEmailSender, fixture_sms::second_otp};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TestMsg {
    pub to_phone: String,
    pub content: String,
}

pub struct TestSmsSender {
    msgs: Arc<Mutex<Vec<TestMsg>>>,
}

impl TestSmsSender {
    pub async fn all_msgs(&self) -> Vec<TestMsg> {
        let msgs = self.msgs.lock().unwrap();

        return msgs.iter().map(|m| m.clone()).collect::<Vec<TestMsg>>();
    }

    /// The one-time code in the last text sent.
    pub async fn last_otp(&self) -> String {
        let msgs = self.msgs.lock().unwrap();
        let content = &msgs.last().expect("no text sent").content;

        regex::Regex::new(r"ant-[a-z0-9]{5}")
            .unwrap()
            .find(content)
            .expect("no one-time code in the text")
            .as_str()
            .to_string()
    }
}

#[async_trait::async_trait]
impl SmsSender for TestSmsSender {
    async fn send_msg(&self, to_phone: &str, content: &str) -> Result<String, SmsError> {
        let mut msgs = self.msgs.lock().unwrap();
        msgs.push(TestMsg {
            to_phone: to_phone.to_string(),
            content: content.to_string(),
        });

        Ok("send-id".to_string())
    }
}

/// The version the fixture's server says it is, as a deployed one says its commit number.
pub const VERSION: &str = "4242";

pub struct TestFixture {
    pub client: TestClient,
    /// The metrics port, as main serves it.
    pub metrics: TestClient,
    pub state: InnerApiState,
    _guard: TestDatabase,
    _consul: ConsulFixture,
}

pub struct FixtureOptions {
    enable_throttle: bool,
    seed: [u8; 32],
    x_ant_names: usize,
}

impl FixtureOptions {
    pub fn new() -> Self {
        FixtureOptions {
            enable_throttle: false,
            seed: [123u8; 32],
            x_ant_names: X_ANT_NAMES,
        }
    }

    pub fn with_throttle(mut self) -> Self {
        self.enable_throttle = true;

        self
    }

    /// How many released names the x-ant header is taken from before they're read again, fewer
    /// than prod's so a test runs out of them in a few requests.
    pub fn with_x_ant_names(mut self, names: usize) -> Self {
        self.x_ant_names = names;

        self
    }
}

pub fn get_auth_cookie(headers: &HeaderMap) -> String {
    headers
        .get_all(SET_COOKIE)
        .iter()
        .find(|h| h.to_str().unwrap().contains("typesofants_auth"))
        .unwrap()
        .to_str()
        .unwrap()
        .to_string()
}

pub fn get_telemetry_cookie(headers: &HeaderMap) -> String {
    headers
        .get_all(SET_COOKIE)
        .iter()
        .find(|h| h.to_str().unwrap().contains("typesofants_telemetry"))
        .unwrap()
        .to_str()
        .unwrap()
        .to_string()
}

impl TestFixture {
    /// Get a test webserver connected to a test database.
    /// The database has been bootstrapped with the most modern schema.
    pub async fn new(opts: FixtureOptions) -> Self {
        unsafe { set_var("TYPESOFANTS_SECRET_DIR", "./tests/integration/test-secrets") };

        let db = TestDatabase::new("ant-data-farm").await;
        let sms = TestSmsSender {
            msgs: Arc::new(Mutex::new(vec![])),
        };

        let consul = ConsulFixture::new().await;

        let dao = Arc::new(AntDataFarmClient::connect(&db.config).await.unwrap());
        let mut telemetry = Telemetry::new("ant-on-the-web");
        let metrics = telemetry.register(Metrics::register);
        let state = InnerApiState {
            static_dir: PathBuf::from("./tests/integration/test-static"),

            sd: Arc::new(ServiceDiscovery::new(
                consul.port(),
                ant_library::sd::Role::Prod,
            )),

            version: VERSION.to_string(),
            x_ant: Arc::new(
                XAntNames::load(dao.clone(), opts.x_ant_names)
                    .await
                    .unwrap(),
            ),
            released: Arc::new(ReleasedAnts::new(dao.clone())),
            dao,
            sms: Arc::new(sms),
            email: Arc::new(TestEmailSender::new()),
            github: Arc::new(TestGithubStats::new()),

            rng: Arc::new(TestSeededRng::from_seed(opts.seed)),
            clock: Arc::new(TestClock::new(1_000_000_000)),

            metrics,
        };
        let app = make_routes(
            &state,
            ApiOptions {
                tps: match opts.enable_throttle {
                    true => 25,
                    false => 999_999,
                },
            },
        )
        .unwrap();

        return TestFixture {
            client: TestClient::new(app).await,
            metrics: TestClient::new(telemetry.metrics_router()).await,
            state: state,
            _guard: db,
            _consul: consul,
        };
    }

    /// ant_on_the_web_invalid_auth_tokens_total, as the metrics port serves it.
    pub async fn invalid_auth_tokens(&self) -> u64 {
        let body = self.metrics.get("/metrics").send().await.text().await;
        body.lines()
            .find_map(|l| l.strip_prefix("ant_on_the_web_invalid_auth_tokens_total "))
            .unwrap_or_else(|| panic!("no invalid_auth_tokens in metrics: {body}"))
            .parse()
            .unwrap()
    }

    /// Connections every request has taken from the pool so far.
    pub fn checkouts(&self) -> u64 {
        self.state.dao.pool.state().statistics.get_started
    }

    /// Waits for what requests spawned, like the telemetry they write, to give its connection back.
    pub async fn settled(&self) {
        for _ in 0..50 {
            let state = self.state.dao.pool.state();
            if state.connections == state.idle_connections {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    /// Get a test webserver and database, along with a valid COOKIE header value.
    pub async fn with_auth(opts: FixtureOptions) -> (Self, String) {
        let (fixture, cookie) = TestFixture::with_weak_auth(opts).await;

        {
            let req = AddPhoneNumberRequest {
                phone_number: "+1 (111) 222-3333".to_string(),
                force_send: true,
            };

            let res = fixture
                .client
                .post("/api/users/phone-number")
                .header("Cookie", cookie.as_str())
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);

            let body: AddPhoneNumberResponse = res.json().await;
            assert_eq!(body.resolution, AddResolution::Added);
        };

        let cookie = {
            let req = VerificationAttemptRequest {
                method: VerificationSubmission::Phone {
                    phone_number: "+1 (111) 222-3333".to_string(),
                    otp: first_otp(),
                },
            };

            let res = fixture
                .client
                .post("/api/users/verification-attempt")
                .header("Cookie", cookie.as_str())
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);

            get_auth_cookie(res.headers())
        };

        {
            let req = AddEmailRequest {
                email: "email@domain.com".to_string(),
                force_send: true,
            };

            let res = fixture
                .client
                .post("/api/users/email")
                .header("Cookie", cookie.as_str())
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);

            let body: AddEmailResponse = res.json().await;
            assert_eq!(body.resolution, AddResolution::Added);
        };

        let cookie = {
            let req = VerificationAttemptRequest {
                method: VerificationSubmission::Email {
                    email: "email@domain.com".to_string(),
                    otp: second_otp(),
                },
            };

            let res = fixture
                .client
                .post("/api/users/verification-attempt")
                .header("Cookie", cookie.as_str())
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);

            get_auth_cookie(res.headers())
        };

        return (fixture, cookie);
    }

    /// Get a router and cookie pair that has not performed 2fa verification yet.
    pub async fn with_weak_auth(opts: FixtureOptions) -> (Self, String) {
        let fixture = TestFixture::new(opts).await;

        {
            let req = SignupRequest {
                username: "user".to_string(),
                password: "my-ant-password".to_string(),
                password2: "my-ant-password".to_string(),
            };
            let res = fixture
                .client
                .post("/api/users/signup")
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);
            assert_json_eq!(
                serde_json::from_str::<serde_json::Value>(&res.text().await).unwrap(),
                json!({ "__type": "SignupResponse" })
            );
        }

        let token = {
            let req = LoginRequest {
                method: LoginMethod::Username("user".to_string()),
                password: "my-ant-password".to_string(),
            };

            let res = fixture
                .client
                .post("/api/users/login")
                .json(&req)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);
            let res: LoginResponse = res.json().await;
            res.access_token
        };

        return (fixture, format!("typesofants_auth={}", token));
    }

    pub async fn with_admin_auth(opts: FixtureOptions) -> (Self, String) {
        let (fixture, cookie) = TestFixture::with_auth(opts).await;

        let user = {
            let res = fixture
                .client
                .get("/api/users/user")
                .header("Cookie", &cookie)
                .send()
                .await;

            assert_eq!(res.status(), StatusCode::OK);

            let body: GetUserResponse = res.json().await;

            body.user
        };

        fixture
            .state
            .dao
            .users
            .change_user_role(&user.user_id, "admin")
            .await
            .unwrap();

        (fixture, cookie)
    }
}
