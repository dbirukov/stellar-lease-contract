#![no_std]

use soroban_sdk::{
    contract, contracterror, contractevent, contractimpl, contracttype, token, Address, Env,
    Symbol, Vec,
};

#[contract]
pub struct LeaseMarket;

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Placement {
    pub poi_id: u64,
    pub slot: Symbol,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Listing {
    pub id: u64,
    pub asset: Address,
    pub price: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Lease {
    pub placement: Placement,
    pub starts_at: u64,
    pub ends_at: u64,
    pub owner: Address,
    pub ownership_revision: u64,
    pub listing: Option<Listing>,
    pub last_listing_id: u64,
}

#[contracttype]
enum Key {
    Admin,
    Assets,
    Lease(u64),
    Placement(Placement),
}

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    InvalidLease = 1,
    AlreadyIssued = 2,
    MissingLease = 3,
    InactiveLease = 4,
    InvalidListing = 5,
    ListingExists = 6,
    StaleListing = 7,
    SelfPurchase = 8,
}

#[contractevent]
pub struct LeasePurchased {
    #[topic]
    pub lease_id: u64,
    #[topic]
    pub listing_id: u64,
    pub seller: Address,
    pub buyer: Address,
    pub asset: Address,
    pub price: i128,
    pub ownership_revision: u64,
}

#[contractimpl]
impl LeaseMarket {
    pub fn __constructor(env: Env, admin: Address, assets: Vec<Address>) {
        admin.require_auth();
        env.storage().instance().set(&Key::Admin, &admin);
        env.storage().instance().set(&Key::Assets, &assets);
    }

    pub fn mint(
        env: Env,
        lease_id: u64,
        placement: Placement,
        owner: Address,
        starts_at: u64,
        ends_at: u64,
    ) -> Result<(), Error> {
        let admin: Address = env.storage().instance().get(&Key::Admin).unwrap();
        admin.require_auth();
        if lease_id == 0 || placement.poi_id == 0 || starts_at >= ends_at
            || ends_at <= env.ledger().timestamp()
        {
            return Err(Error::InvalidLease);
        }

        let storage = env.storage().persistent();
        let placement_key = Key::Placement(placement.clone());
        if storage.has(&Key::Lease(lease_id)) || storage.has(&placement_key) {
            return Err(Error::AlreadyIssued);
        }

        storage.set(&placement_key, &lease_id);
        let ttl = env.storage().max_ttl();
        storage.extend_ttl(&placement_key, ttl / 2, ttl);
        save(
            &env,
            lease_id,
            &Lease {
                placement,
                starts_at,
                ends_at,
                owner,
                ownership_revision: 1,
                listing: None,
                last_listing_id: 0,
            },
        );
        Ok(())
    }

    pub fn lease(env: Env, lease_id: u64) -> Result<Lease, Error> {
        env.storage()
            .persistent()
            .get(&Key::Lease(lease_id))
            .ok_or(Error::MissingLease)
    }

    pub fn list(env: Env, lease_id: u64, asset: Address, price: i128) -> Result<u64, Error> {
        let mut lease = Self::lease(env.clone(), lease_id)?;
        lease.owner.require_auth();
        require_active(&env, &lease)?;
        if lease.listing.is_some() {
            return Err(Error::ListingExists);
        }
        let assets: Vec<Address> = env.storage().instance().get(&Key::Assets).unwrap();
        if price <= 0 || !assets.contains(&asset) {
            return Err(Error::InvalidListing);
        }

        lease.last_listing_id += 1;
        let id = lease.last_listing_id;
        lease.listing = Some(Listing { id, asset, price });
        save(&env, lease_id, &lease);
        Ok(id)
    }

    pub fn cancel(env: Env, lease_id: u64, listing_id: u64) -> Result<(), Error> {
        let mut lease = Self::lease(env.clone(), lease_id)?;
        lease.owner.require_auth();
        if lease.listing.as_ref().map(|listing| listing.id) != Some(listing_id) {
            return Err(Error::StaleListing);
        }
        lease.listing = None;
        save(&env, lease_id, &lease);
        Ok(())
    }

    pub fn buy(
        env: Env,
        lease_id: u64,
        listing_id: u64,
        buyer: Address,
        asset: Address,
        price: i128,
    ) -> Result<u64, Error> {
        buyer.require_auth();
        let mut lease = Self::lease(env.clone(), lease_id)?;
        require_active(&env, &lease)?;
        let listing = lease.listing.as_ref().ok_or(Error::StaleListing)?;
        if listing.id != listing_id || listing.asset != asset || listing.price != price {
            return Err(Error::StaleListing);
        }
        if lease.owner == buyer {
            return Err(Error::SelfPurchase);
        }

        let seller = lease.owner.clone();
        token::TokenClient::new(&env, &asset).transfer(&buyer, &seller, &price);
        lease.owner = buyer.clone();
        lease.ownership_revision += 1;
        lease.listing = None;
        save(&env, lease_id, &lease);

        LeasePurchased {
            lease_id,
            listing_id,
            seller,
            buyer,
            asset,
            price,
            ownership_revision: lease.ownership_revision,
        }
        .publish(&env);
        Ok(lease.ownership_revision)
    }
}

fn require_active(env: &Env, lease: &Lease) -> Result<(), Error> {
    let now = env.ledger().timestamp();
    if now < lease.starts_at || now >= lease.ends_at {
        return Err(Error::InactiveLease);
    }
    Ok(())
}

fn save(env: &Env, lease_id: u64, lease: &Lease) {
    let storage = env.storage().persistent();
    let key = Key::Lease(lease_id);
    let ttl = env.storage().max_ttl();
    storage.set(&key, lease);
    storage.extend_ttl(&key, ttl / 2, ttl);
    env.storage().instance().extend_ttl(ttl / 2, ttl);
}
