//! Our bytes vs the official Solana crates, for the same inputs.
//! If the wire format drifted, these are the tests that catch it.

use solana_hash::Hash;
use solana_instruction::{AccountMeta as SdkMeta, Instruction as SdkIx};
use solana_keypair::Keypair as SdkKeypair;
use solana_message::Message as SdkMessage;
use solana_pubkey::Pubkey as SdkPubkey;
use solana_signer::Signer;
use solana_transaction::Transaction as SdkTx;

use solana_tx_kit::{system, AccountMeta, Instruction, Keypair, Message, Pubkey, Transaction};

fn sdk_pk(p: &Pubkey) -> SdkPubkey {
    SdkPubkey::new_from_array(p.0)
}

fn to_sdk(ix: &Instruction) -> SdkIx {
    SdkIx {
        program_id: sdk_pk(&ix.program_id),
        accounts: ix
            .accounts
            .iter()
            .map(|m| SdkMeta {
                pubkey: sdk_pk(&m.pubkey),
                is_signer: m.is_signer,
                is_writable: m.is_writable,
            })
            .collect(),
        data: ix.data.clone(),
    }
}

fn sdk_keypair(seed: [u8; 32]) -> SdkKeypair {
    SdkKeypair::new_from_array(seed)
}

#[test]
fn transfer_matches_sdk_byte_for_byte() {
    let seed = [11u8; 32];
    let ours = Keypair::from_seed(seed);
    let theirs = sdk_keypair(seed);
    assert_eq!(ours.pubkey().0, theirs.pubkey().to_bytes());

    let to = Pubkey([0xab; 32]);
    let blockhash = [0x5a; 32];
    let ix = system::transfer(&ours.pubkey(), &to, 1_500_000);

    let msg = Message::new(std::slice::from_ref(&ix), &ours.pubkey(), blockhash).unwrap();
    let tx = Transaction::sign(msg, &[&ours]).unwrap();

    let sdk_msg = SdkMessage::new_with_blockhash(
        &[to_sdk(&ix)],
        Some(&theirs.pubkey()),
        &Hash::new_from_array(blockhash),
    );
    let sdk_tx = SdkTx::new(&[&theirs], sdk_msg.clone(), Hash::new_from_array(blockhash));

    assert_eq!(tx.message.serialize(), sdk_msg.serialize());
    // ed25519 is deterministic, so the signed transactions match too
    assert_eq!(tx.serialize(), bincode::serialize(&sdk_tx).unwrap());
}

#[test]
fn key_ordering_matches_sdk_with_mixed_accounts() {
    let payer = Keypair::from_seed([1; 32]);
    let cosigner = Keypair::from_seed([2; 32]);
    let ro_signer = Keypair::from_seed([3; 32]);

    // keys picked so that insertion order and byte order disagree
    let program_a = Pubkey([0xf0; 32]);
    let program_b = Pubkey([0x01; 32]);
    let w1 = Pubkey([0x90; 32]);
    let w2 = Pubkey([0x10; 32]);
    let ro = Pubkey([0x50; 32]);

    let meta = |pubkey, is_signer, is_writable| AccountMeta {
        pubkey,
        is_signer,
        is_writable,
    };
    let ixs = vec![
        Instruction {
            program_id: program_a,
            accounts: vec![
                meta(w1, false, true),
                meta(ro_signer.pubkey(), true, false),
                meta(ro, false, false),
            ],
            data: vec![1, 2, 3],
        },
        Instruction {
            program_id: program_b,
            accounts: vec![
                meta(w2, false, true),
                meta(cosigner.pubkey(), true, true),
                // same key, weaker flags: must merge to writable
                meta(w1, false, false),
                // program_a used as a plain account
                meta(program_a, false, false),
            ],
            data: vec![9; 40],
        },
    ];
    let blockhash = [0x22; 32];

    let msg = Message::new(&ixs, &payer.pubkey(), blockhash).unwrap();
    let tx = Transaction::sign(msg, &[&ro_signer, &payer, &cosigner]).unwrap();
    assert!(tx.verify());

    let sdk_ixs: Vec<SdkIx> = ixs.iter().map(to_sdk).collect();
    let signers = [
        sdk_keypair([1; 32]),
        sdk_keypair([2; 32]),
        sdk_keypair([3; 32]),
    ];
    let sdk_msg = SdkMessage::new_with_blockhash(
        &sdk_ixs,
        Some(&signers[0].pubkey()),
        &Hash::new_from_array(blockhash),
    );
    let sdk_tx = SdkTx::new(
        &[&signers[0], &signers[1], &signers[2]],
        sdk_msg.clone(),
        Hash::new_from_array(blockhash),
    );

    assert_eq!(tx.message.serialize(), sdk_msg.serialize());
    assert_eq!(tx.serialize(), bincode::serialize(&sdk_tx).unwrap());
}
