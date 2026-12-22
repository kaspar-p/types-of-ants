use crate::{api::DeleteRouteRequest, route::Route};

/// ant-gateway-config's API, as ant-zookeeper calls it.
#[derive(Clone)]
pub struct AntGatewayConfigClient {
    client: reqwest::Client,
    endpoint: String,
}

impl AntGatewayConfigClient {
    /// `endpoint` is like http://antworker001:3261.
    pub fn new(endpoint: String) -> Self {
        Self {
            client: reqwest::Client::new(),
            endpoint,
        }
    }

    pub async fn list_routes(&self) -> Result<Vec<Route>, anyhow::Error> {
        Ok(self
            .client
            .get(format!("{}/routes/routes", self.endpoint))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }

    pub async fn put_route(&self, route: &Route) -> Result<(), anyhow::Error> {
        let res = self
            .client
            .put(format!("{}/routes/route", self.endpoint))
            .json(route)
            .send()
            .await?;
        if !res.status().is_success() {
            anyhow::bail!(
                "route {} for {} ({}): {} {}",
                route.domain,
                route.project,
                route.env,
                res.status(),
                res.text().await.unwrap_or_default()
            );
        }
        Ok(())
    }

    pub async fn delete_route(&self, req: &DeleteRouteRequest) -> Result<(), anyhow::Error> {
        self.client
            .delete(format!("{}/routes/route", self.endpoint))
            .json(req)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}

/// Makes a client for the ant-gateway-config on a host. Tests swap it for a local one.
pub trait AntGatewayConfigClientFactory: Send + Sync {
    /// `address` is the host's full name, like antworker002.hosts.typesofants.org: a bare host ID
    /// resolves only on the LAN.
    fn new_client(&self, address: &str) -> AntGatewayConfigClient;
}

/// Its port, from its anthill.json.
pub const PORT: u16 = 3261;

pub struct RemoteAntGatewayConfigClientFactory;

impl AntGatewayConfigClientFactory for RemoteAntGatewayConfigClientFactory {
    fn new_client(&self, address: &str) -> AntGatewayConfigClient {
        AntGatewayConfigClient::new(format!("http://{address}:{PORT}"))
    }
}
