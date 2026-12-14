use super::*;

#[derive(Clone, Copy, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Notifications {
    pub dialog: bool,
    pub completed: bool,
    pub failed: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            dialog: true,
            completed: false,
            failed: true,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq)]
pub struct Settings {
    #[serde(default)]
    pub theme: Theme,
    #[serde(default)]
    pub notifications: Notifications,
    #[serde(default = "default_timeout")]
    pub confirmation_timeout: u64,
    #[serde(default)]
    pub progress: windows::Preferences,
    pub connections: usize,
    #[serde(default = "origin_default")]
    pub origin: usize,
    pub maximum: usize,
    pub concurrent: usize,
    pub retries: usize,
    pub backoff: u64,
    pub connect: u64,
    pub read: u64,
}

fn origin_default() -> usize {
    32
}
fn default_timeout() -> u64 {
    60
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Default::default(),
            notifications: Default::default(),
            confirmation_timeout: default_timeout(),
            progress: Default::default(),
            connections: 8,
            origin: origin_default(),
            maximum: 32,
            concurrent: 3,
            retries: 5,
            backoff: 1,
            connect: 15,
            read: 30,
        }
    }
}

impl Settings {
    pub fn validate(self) -> R<Self> {
        anyhow::ensure!(
            matches!(self.confirmation_timeout, 0 | 30 | 60 | 120 | 300),
            "Invalid confirmation timeout"
        );
        anyhow::ensure!(
            (1..=32).contains(&self.origin)
                && (1..=32).contains(&self.maximum)
                && (1..=self.maximum).contains(&self.connections),
            "Connections must be within the selected maximum (1–32)"
        );
        anyhow::ensure!(
            (1..=32).contains(&self.concurrent)
                && self.retries <= 5
                && (1..=60).contains(&self.backoff)
                && (1..=3600).contains(&self.connect)
                && (1..=3600).contains(&self.read),
            "Settings are outside their allowed ranges"
        );
        Ok(self)
    }

    pub fn load(db: &Connection) -> R<Self> {
        use rusqlite::OptionalExtension;
        let data: Option<String> = db
            .query_row("SELECT data FROM engine WHERE id=1", [], |r| r.get(0))
            .optional()?;
        match data {
            Some(s) => serde_json::from_str::<Self>(&s)?.validate(),
            None => Ok(Self::default()),
        }
    }

    pub fn save(self, db: &Connection) -> R<()> {
        self.validate()?;
        db.execute(
            "INSERT OR REPLACE INTO engine(id,data) VALUES(1,?)",
            [serde_json::to_string(&self)?],
        )?;
        Ok(())
    }

    pub fn delay(self, attempt: usize) -> u64 {
        self.backoff << attempt
    }

    pub fn client(self) -> R<reqwest::Client> {
        let builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(self.connect))
            .read_timeout(Duration::from_secs(self.read));
        Ok(builder.build()?)
    }
}
