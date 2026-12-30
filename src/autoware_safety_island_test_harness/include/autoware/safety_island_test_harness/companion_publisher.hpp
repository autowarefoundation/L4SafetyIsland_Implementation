// Copyright 2026 The Autoware Foundation
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#ifndef AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__COMPANION_PUBLISHER_HPP_
#define AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__COMPANION_PUBLISHER_HPP_

#include <rclcpp/rclcpp.hpp>

#include <std_msgs/msg/u_int8_multi_array.hpp>

#include <chrono>
#include <cstddef>
#include <cstdint>
#include <string>
#include <vector>

namespace autoware::safety_island_test_harness
{

// The prefix of a companion topic: the companion of /a/b is /si/e2e/a/b.
constexpr const char * kCompanionPrefix = "/si/e2e";

// CRC-32/ISO-HDLC, the companion frame's.
inline std::uint32_t companion_crc32(std::uint32_t crc, const std::uint8_t * data, std::size_t len)
{
  for (std::size_t i = 0; i < len; ++i) {
    crc ^= data[i];
    for (int bit = 0; bit < 8; ++bit) {
      crc = (crc >> 1) ^ (0xEDB88320U & (0U - (crc & 1U)));
    }
  }
  return crc;
}

// The wall clock less age_ms, in ns since the Unix epoch: a frame's stamp.
inline std::uint64_t companion_stamp_ns(std::int64_t age_ms = 0)
{
  const auto wall = std::chrono::system_clock::now() - std::chrono::milliseconds(age_ms);
  return static_cast<std::uint64_t>(
    std::chrono::duration_cast<std::chrono::nanoseconds>(wall.time_since_epoch()).count());
}

// The CDR of the std_msgs/msg/UInt8MultiArray that carries one SI-E2E
// companion frame (nano-ros nros_rmw::companion): data_id u16, counter u8,
// length u32, stamp u64 ns and a CRC-32 over those 15 bytes and the payload,
// all big-endian, then the payload, the message's CDR as rmw_serialize emits
// it (encapsulation first).
inline std::vector<std::uint8_t> companion_message(
  std::uint16_t data_id, std::uint8_t counter, std::uint64_t stamp_ns, const std::uint8_t * payload,
  std::size_t len)
{
  constexpr std::size_t kHeaderBytes = 19;
  constexpr std::size_t kCrcCoveredBytes = 15;
  std::vector<std::uint8_t> head;
  const auto put_be = [&head](std::uint64_t value, int bytes) {
    for (int i = bytes - 1; i >= 0; --i) {
      head.push_back(static_cast<std::uint8_t>(value >> (8 * i)));
    }
  };
  put_be(data_id, 2);
  head.push_back(counter);
  put_be(len, 4);
  put_be(stamp_ns, 8);
  const std::uint32_t crc =
    companion_crc32(companion_crc32(0xFFFFFFFFU, head.data(), kCrcCoveredBytes), payload, len) ^
    0xFFFFFFFFU;
  put_be(crc, 4);

  // Encapsulation (CDR little-endian), an empty layout, the length of data.
  std::vector<std::uint8_t> message{0x00, 0x01, 0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0};
  const auto frame_len = static_cast<std::uint32_t>(kHeaderBytes + len);
  for (int i = 0; i < 4; ++i) {
    message.push_back(static_cast<std::uint8_t>(frame_len >> (8 * i)));
  }
  message.insert(message.end(), head.begin(), head.end());
  message.insert(message.end(), payload, payload + len);
  return message;
}

// A test image's publisher of an HPC interface the island receives with E2E
// (design V1.0 section 8.1): every message goes out as itself and as a
// companion frame on its companion topic, as the HPC's preload library sends
// it. A nano-ros C++ publisher sends no companion frame itself. With Data ID
// 0 it sends the message alone.
template <typename M>
class CompanionPublisher
{
public:
  CompanionPublisher() = default;
  CompanionPublisher(rclcpp::Node & node, const std::string & topic, std::uint16_t data_id)
  : plain_(node.create_publisher<M>(topic, 1)), data_id_(data_id)
  {
    if (data_id_ != 0) {
      framed_ = node.create_publisher<std_msgs::msg::UInt8MultiArray>(
        std::string(kCompanionPrefix) + topic, 1);
    }
  }

  // Publish msg, and its frame; false when the frame could not be sent.
  bool publish(const M & msg) const
  {
    plain_->publish(msg);
    if (data_id_ == 0) {
      return true;
    }
    std::vector<std::uint8_t> cdr(M::SERIALIZED_SIZE_MAX);
    std::size_t len = 0;
    if (M::ffi_serialize(&msg, cdr.data(), cdr.size(), &len) != 0) {
      return false;
    }
    const auto message =
      companion_message(data_id_, counter_, companion_stamp_ns(), cdr.data(), len);
    ++counter_;
    return framed_->publish_serialized(message.data(), message.size()).ok();
  }

private:
  typename rclcpp::Publisher<M>::SharedPtr plain_;
  rclcpp::Publisher<std_msgs::msg::UInt8MultiArray>::SharedPtr framed_;
  std::uint16_t data_id_{0};
  // The frames' counter, which a publish moves.
  mutable std::uint8_t counter_{0};
};

}  // namespace autoware::safety_island_test_harness

#endif  // AUTOWARE__SAFETY_ISLAND_TEST_HARNESS__COMPANION_PUBLISHER_HPP_
