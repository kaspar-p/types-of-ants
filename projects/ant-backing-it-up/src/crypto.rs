use aes_gcm::{
    aead::{Aead, Generate},
    Aes256Gcm, KeyInit, Nonce,
};

pub fn decrypt_backup(nonce: &Vec<u8>, ciphertext: &Vec<u8>) -> Vec<u8> {
    let key = ant_library::secret::load_secret_binary("ant_backing_it_up_key")
        .expect("ant_backing_it_up_key secret");
    let cipher = Aes256Gcm::new_from_slice(&key[0..32]).expect("256 bit key");

    let plaintext = cipher
        .decrypt(
            &Nonce::try_from(nonce.as_slice()).expect("12 byte nonce"),
            ciphertext.as_slice(),
        )
        .expect("decrypt");

    plaintext
}

pub struct Encryption {
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
}

pub fn encrypt_backup(plaintext: &Vec<u8>) -> Encryption {
    let key = ant_library::secret::load_secret_binary("ant_backing_it_up_key")
        .expect("ant_backing_it_up_key secret");

    let cipher = Aes256Gcm::new_from_slice(&key[0..32]).expect("256 bit key");
    let nonce = Nonce::generate(); // Unique per file

    let ciphertext = cipher.encrypt(&nonce, plaintext.as_ref()).unwrap();

    Encryption {
        ciphertext,
        nonce: nonce.to_vec(),
    }
}
