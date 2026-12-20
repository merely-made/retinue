```no_run
#[cfg(feature = "tokio")]
async fn demo() {
use retinue::endpoint::Endpoint;
use retinue::identity::PrivateIdentity;
use retinue::lossy::{self, LossModel};
let a = Endpoint::new(PrivateIdentity::from_secret_bytes(&[1u8; 64]));
let b = Endpoint::new(PrivateIdentity::from_secret_bytes(&[2u8; 64]));
lossy::connect(
    &a,
    &b,
    LossModel::new(1).drop_per_mille(200).max_delay_ms(40),
    LossModel::new(2).drop_per_mille(200).max_delay_ms(40),
);
}
```
