// SPDX-License-Identifier: AGPL-3.0-only

//! Naming where a photo was taken, offline, from GeoNames' gazetteer: the
//! largest place whose reach covers the point, else the nearest, with its
//! region and country.
//!
//! A place reaches `sqrt(population) / 120` km from its centre, so Times
//! Square is New York's (24 km) rather than Weehawken's across the river,
//! which is nearer but reaches 1 km, while a town on a metropolis's edge
//! keeps its own name.
//!
//! The gazetteer is `places.tsv`, which `packaging/geonames/derive.awk`
//! derives from GeoNames' dump (CC BY 4.0); its header says how.

use std::collections::HashMap;

/// A place farther than this from a photo didn't name where it was taken.
const MAX_CITY_KM: f64 = 30.0;
/// Past this the photo was far from anywhere (at sea, in a wilderness), and
/// even its country is a guess.
const MAX_COUNTRY_KM: f64 = 150.0;
const EARTH_KM: f64 = 6371.0;
/// A place's reach is `sqrt(population) / REACH_DIVISOR` km.
const REACH_DIVISOR: f64 = 120.0;

/// The places a photo was taken in, outermost first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Whereabouts {
    pub country: Named,
    /// The first-level region (a state, a province), when GeoNames has one.
    pub region: Option<Named>,
    /// The nearest town or city, when it's near enough.
    pub city: Option<Named>,
}

/// A place's stable key and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    /// `FR`, `FR.11`, `geonames:2988507`.
    pub key: String,
    pub name: String,
}

struct City {
    id: u32,
    latitude: f32,
    longitude: f32,
    population: u32,
    region: String,
    name: String,
}

/// GeoNames' populated places, indexed for nearest-neighbour lookups.
pub struct Gazetteer {
    countries: HashMap<String, String>,
    regions: HashMap<String, String>,
    cities: Vec<City>,
    /// Cities by their one-degree cell.
    cells: HashMap<(i32, i32), Vec<u32>>,
}

impl std::fmt::Debug for Gazetteer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gazetteer")
            .field("cities", &self.cities.len())
            .finish_non_exhaustive()
    }
}

fn cell(latitude: f64, longitude: f64) -> (i32, i32) {
    (latitude.floor() as i32, longitude.floor() as i32)
}

/// Great-circle distance in kilometres.
fn haversine(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (la1, lo1, la2, lo2) = (
        a.0.to_radians(),
        a.1.to_radians(),
        b.0.to_radians(),
        b.1.to_radians(),
    );
    let h = ((la2 - la1) / 2.0).sin().powi(2)
        + la1.cos() * la2.cos() * ((lo2 - lo1) / 2.0).sin().powi(2);
    2.0 * EARTH_KM * h.sqrt().asin()
}

impl Gazetteer {
    /// Parses `places.tsv`. Lines it doesn't understand are skipped, so a
    /// newer derivation with more columns still loads.
    pub fn parse(text: &str) -> Self {
        let mut gazetteer = Self {
            countries: HashMap::new(),
            regions: HashMap::new(),
            cities: Vec::new(),
            cells: HashMap::new(),
        };
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields.as_slice() {
                ["C", code, name, ..] => {
                    gazetteer
                        .countries
                        .insert((*code).to_string(), (*name).to_string());
                }
                ["A", code, name, ..] => {
                    gazetteer
                        .regions
                        .insert((*code).to_string(), (*name).to_string());
                }
                ["P", id, latitude, longitude, region, name, rest @ ..] => {
                    let (Ok(id), Ok(latitude), Ok(longitude)) = (
                        id.parse(),
                        latitude.parse::<f32>(),
                        longitude.parse::<f32>(),
                    ) else {
                        continue;
                    };
                    let index = gazetteer.cities.len() as u32;
                    gazetteer
                        .cells
                        .entry(cell(f64::from(latitude), f64::from(longitude)))
                        .or_default()
                        .push(index);
                    gazetteer.cities.push(City {
                        id,
                        latitude,
                        longitude,
                        population: rest.first().and_then(|p| p.parse().ok()).unwrap_or(0),
                        region: (*region).to_string(),
                        name: (*name).to_string(),
                    });
                }
                _ => {}
            }
        }
        gazetteer
    }

    /// How many places it knows.
    pub fn len(&self) -> usize {
        self.cities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cities.is_empty()
    }

    /// The place a point is in and how far it is, in kilometres: the most
    /// populous whose reach covers it, else the nearest.
    fn nearest(&self, latitude: f64, longitude: f64) -> Option<(&City, f64)> {
        let (row, column) = cell(latitude, longitude);
        let mut nearest: Option<(&City, f64)> = None;
        let mut covering: Option<(&City, f64)> = None;
        // Rings of cells outward; a degree of latitude is 111 km, so two
        // rings cover the farthest distance that names anything.
        for ring in 0i32..=2 {
            for dr in -ring..=ring {
                for dc in -ring..=ring {
                    if dr.abs() != ring && dc.abs() != ring {
                        continue;
                    }
                    // Longitude wraps at the antimeridian.
                    let wrapped = (column + dc + 180).rem_euclid(360) - 180;
                    for &index in self.cells.get(&(row + dr, wrapped)).into_iter().flatten() {
                        let city = &self.cities[index as usize];
                        let distance = haversine(
                            (latitude, longitude),
                            (f64::from(city.latitude), f64::from(city.longitude)),
                        );
                        if nearest.is_none_or(|(_, best)| distance < best) {
                            nearest = Some((city, distance));
                        }
                        let reach = f64::from(city.population).sqrt() / REACH_DIVISOR;
                        if distance <= reach
                            && covering.is_none_or(|(best, _)| city.population > best.population)
                        {
                            covering = Some((city, distance));
                        }
                    }
                }
            }
        }
        covering.or(nearest)
    }

    /// Where a point is, or `None` far from any place.
    pub fn locate(&self, latitude: f64, longitude: f64) -> Option<Whereabouts> {
        if !latitude.is_finite() || !longitude.is_finite() || latitude.abs() > 90.0 {
            return None;
        }
        let (city, distance) = self.nearest(latitude, longitude)?;
        if distance > MAX_COUNTRY_KM {
            return None;
        }
        let country_code = city.region.split('.').next().unwrap_or_default();
        let country = Named {
            key: country_code.to_string(),
            name: self.countries.get(country_code)?.clone(),
        };
        let region = self.regions.get(&city.region).map(|name| Named {
            key: city.region.clone(),
            name: name.clone(),
        });
        let city = (distance <= MAX_CITY_KM).then(|| Named {
            key: format!("geonames:{}", city.id),
            name: city.name.clone(),
        });
        Some(Whereabouts {
            country,
            region,
            city,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACES: &str = "# header\n\
        C\tFR\tFrance\n\
        C\tUS\tUnited States\n\
        C\tFJ\tFiji\n\
        A\tFR.11\tÎle-de-France\n\
        A\tUS.TX\tTexas\n\
        P\t2988507\t48.8534\t2.3488\tFR.11\tParis\t2138551\n\
        P\t2988394\t48.8637\t2.2769\tFR.11\tParis 16 Passy\t159386\n\
        P\t2988621\t48.8000\t2.4333\tFR.11\tCréteil\n\
        P\t4717560\t33.6609\t-95.5555\tUS.TX\tParis\n\
        P\t2198148\t-16.8000\t179.9500\tFJ.03\tLabasa\n\
        garbage line\n";

    #[test]
    fn names_the_city_a_point_is_in_with_its_region_and_country() {
        let gazetteer = Gazetteer::parse(PLACES);
        assert_eq!(gazetteer.len(), 5);
        // Nearer to Passy, but within Paris's reach, which is larger.
        let eiffel = gazetteer.locate(48.8584, 2.2945).unwrap();
        assert_eq!(eiffel.country.name, "France");
        assert_eq!(eiffel.region.unwrap().name, "Île-de-France");
        assert_eq!(eiffel.city.unwrap().key, "geonames:2988507");
        let texas = gazetteer.locate(33.66, -95.50).unwrap();
        assert_eq!(texas.city.unwrap().name, "Paris");
        assert_eq!(texas.region.unwrap().key, "US.TX");
    }

    #[test]
    fn far_from_a_city_names_only_the_country_and_far_from_all_nothing() {
        let gazetteer = Gazetteer::parse(PLACES);
        let countryside = gazetteer.locate(49.5, 3.0).unwrap();
        assert_eq!(countryside.country.key, "FR");
        assert!(countryside.city.is_none());
        assert!(gazetteer.locate(0.0, -30.0).is_none());
    }

    #[test]
    fn looks_across_the_antimeridian_and_misses_unknown_regions() {
        let gazetteer = Gazetteer::parse(PLACES);
        let fiji = gazetteer.locate(-16.8, -179.95).unwrap();
        assert_eq!(fiji.city.unwrap().name, "Labasa");
        assert!(fiji.region.is_none());
    }
}
