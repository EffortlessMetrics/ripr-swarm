<!-- section: Fixed -->
- Python route analysis no longer names the application a factory-built client fixture (`TestClient(build_app())`) targets when an autouse fixture, or a fixture the test requests, spells the factory and so can rebind it. Such tests now read `static_unknown` instead of carrying the route's oracle and a repair card (#19407).
