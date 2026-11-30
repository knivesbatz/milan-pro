//! The filtered xenon projector spectrum a release print is judged under.
//!
//! Ported from fotufilm-engine (https://github.com/DhaliwalX/fotufilm-engine), Copyright 2026 MUAStudio Inc.,
//! Apache-2.0; changes: transcribed from Swift (`Illuminant.measuredXenonProjection`) into Rust, values unchanged.
//!
//! The table itself is not fotufilm's: it is transcribed from `colour.SDS_LIGHT_SOURCES["Kinoton 75P"]` in the
//! colour-science library (https://github.com/colour-science/colour), distributed under the BSD 3-Clause License,
//! whose notice follows in full:
//!
//! Copyright 2013 Colour Developers
//!
//! Redistribution and use in source and binary forms, with or without modification, are permitted provided that the
//! following conditions are met:
//!
//! 1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following
//!    disclaimer.
//!
//! 2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the
//!    following disclaimer in the documentation and/or other materials provided with the distribution.
//!
//! 3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote
//!    products derived from this software without specific prior written permission.
//!
//! THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES,
//! INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
//! DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
//! SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
//! SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY,
//! WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
//! OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//!
//! Naming colour-science is attribution, not an endorsement by the Colour Developers. Upstream, the measurement's
//! provenance is a private communication (Jim Houston to Thomas Mansencal, 2015).
#![allow(clippy::excessive_precision)]

pub const XENON_MEASURED: [f32; 81] = [
    0.136746, 0.20657, 0.281575, 0.381492, 0.477762, 0.58029, 0.680332, 0.752829, 0.783793, 0.796124, 0.831295, 0.891565, 0.96601, 1.007482,
    1.079627, 1.117596, 1.188808, 1.309845, 1.362901, 1.240829, 1.162528, 1.170259, 1.136912, 1.146093, 1.09144, 1.070819, 1.05828, 1.04914,
    1.045223, 1.038052, 1.038052, 1.031067, 1.030798, 1.024933, 1.014342, 1.006031, 1.0, 0.997845, 1.009409, 1.012829, 1.009534, 1.004477, 0.979938,
    0.945534, 0.913741, 0.902674, 0.902922, 0.91571, 0.920497, 0.905554, 0.870881, 0.821181, 0.767668, 0.738798, 0.728746, 0.710694, 0.716394,
    0.716332, 0.672787, 0.560642, 0.420808, 0.292705, 0.180933, 0.105948, 0.061306, 0.042653, 0.0312, 0.026257, 0.018528, 0.017583, 0.016041,
    0.014596, 0.014301, 0.015295, 0.014873, 0.012305, 0.010856, 0.018298, 0.018653, 0.021065, 0.017534,
];
