# boost

Boost 1.74.0, the submodule `boost/`, the Boost superproject
(<https://github.com/boostorg/boost>, tag `boost-1.74.0`), with only the
library submodules `libraries.txt` names checked out
(`scripts/init_third_party.sh`). Licence: BSL-1.0 (`boost/LICENSE_1_0.txt`).

Why: `autoware_utils_geometry` builds on Boost.Geometry, and the trajectory
follower node includes `boost/optional.hpp`; nano-ros provides no Boost. Only
headers: nothing here is a compiled Boost library.

`libraries.txt` is the include closure of the headers the ported packages
use, 39 libraries, found with `bcp` and mapped to the superproject's library
submodules. `CMakeLists.txt` puts each library's `include/` on `boost::boost`.
A port that includes another Boost header adds its library to
`libraries.txt`.
