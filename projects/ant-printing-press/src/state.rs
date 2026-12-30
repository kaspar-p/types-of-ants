use std::sync::Arc;

use crate::roll::Roll;

#[derive(Clone)]
pub struct AntPrintingPressState {
    pub roll: Arc<dyn Roll>,
}
