@check_pr_5075
Feature: Check that PR 5075 does not regress

	Scenario: A `Suspend` that is cleaned up as soon as it has loaded is not rendered
		Given I load the path /5075/suspend
		When I wait 500ms
		And I click the button load
		And I wait 200ms
		Then I see shown has the text false
		And I see late has the text false

	Scenario: <Routes> holds the fallback until the new page has loaded
		Given I load the path /5075/router/nowhere
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		Then I see result has the text not found
		When I click the button to-page
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text not found
		When I click the button release-page
		And I wait 200ms
		Then I see result has the text page
		And I see is_routing has the text false

	Scenario: <Routes> stops holding the fallback when the router is unmounted
		Given I load the path /5075/router/nowhere
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-page
		And I wait 200ms
		Then I see is_routing has the text true
		When I click the button unmount
		And I wait 200ms
		Then I see is_routing has the text false

	Scenario: A nested <Routes> does not hide what the route around it provides
		Given I load the path /5075/team/7
		When I wait 500ms
		Then I see result has the text team 7
		And I see member has the text member
		When I load the path /5075/team/7/list
		And I wait 500ms
		Then I see result has the text list
		And I see after has the text team 7
